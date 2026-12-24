//! Shrinking a finished handout without changing the document.
//!
//! The handouts this app builds carry their pictures inside the PDF, so a file
//! that reads as a few pages of notes weighs one or two megabytes. This module
//! makes that file smaller and leaves everything a reader can see or use alone:
//! the text layer stays a text layer, annotations stay annotations, a form stays
//! a form, and the page count and page size never change.
//!
//! Three levers, each independent, each measured on its own:
//!
//! * **Images.** Embedded pictures are decoded, downsampled when they carry far
//!   more pixels than the page can show, and written back as JPEG. This is where
//!   nearly all of the saving comes from.
//! * **Unreferenced objects.** Objects no part of the document points at are
//!   dropped, which is what several rounds of editing leave behind.
//! * **Object streams.** Small objects are packed into compressed streams and the
//!   file gets a cross-reference stream, which is the modern way to write a PDF.
//!
//! Nothing is written unless the result is smaller *and* a structural comparison
//! of the two files agrees on the page count, every page box, every page's
//! annotations, the form fields and the fonts. A file that cannot be made
//! smaller under those rules is reported and left exactly as it was.
//!
//! The engine keeps no global state and needs no `PDFium` binding: the whole pass
//! runs on the `lopdf` object graph, so it also works on a document the app has
//! never opened.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::{ExtendedColorType, ImageEncoder, RgbImage};
use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream};
use crate::safety::Version;

/// Default JPEG quality for a recompressed picture.
///
/// 75 is the point where a photograph stops losing anything a reader would name;
/// diagrams lose a little edge crispness below it.
pub const DEFAULT_IMAGE_QUALITY: u8 = 75;

/// Default ceiling for how many pixels an image is allowed to keep per inch of
/// the page it is drawn on.
///
/// 200 dpi is sharper than the screen these handouts are read on and still holds
/// up in print. A picture already at or below it is left at its own size.
pub const DEFAULT_MAX_IMAGE_DPI: f32 = 200.0;

/// The smallest saving, in percent, that the readout calls a win.
///
/// Below this it says "barely smaller" instead: a one percent gain on a lecture
/// handout is noise, not something to show as a result.
pub const MEANINGFUL_SAVING_PERCENT: u32 = 5;

/// A picture is only downsampled when the reduction is worth the resampling; a
/// ten per cent trim would soften the image for nothing.
const MIN_DOWNSAMPLE_RATIO: f32 = 0.85;

/// A recompressed picture is only kept when it is at least this much smaller than
/// the bytes it replaces. Below it the original is left in place.
const MIN_IMAGE_GAIN: f32 = 0.92;

/// Pictures below this size are not worth the round trip.
const MIN_IMAGE_BYTES: usize = 2048;

/// How deep a form XObject chain may nest before the placement scan gives up.
const MAX_FORM_DEPTH: u8 = 8;

/// Which levers to run, and how hard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressOptions {
    /// Recompress and, where it is safe, downsample embedded pictures.
    pub recompress_images: bool,
    /// JPEG quality used for a recompressed picture, 1 to 100.
    pub image_quality: u8,
    /// Pixels per inch of drawn page above which a picture is downsampled.
    pub max_image_dpi: f32,
    /// Drop objects nothing in the document refers to.
    pub remove_unreferenced: bool,
    /// Write small objects into compressed object streams.
    pub object_streams: bool,
}

impl Default for CompressOptions {
    fn default() -> Self {
        Self {
            recompress_images: true,
            image_quality: DEFAULT_IMAGE_QUALITY,
            max_image_dpi: DEFAULT_MAX_IMAGE_DPI,
            remove_unreferenced: true,
            object_streams: true,
        }
    }
}

impl CompressOptions {
    /// One lever on, everything else off, for measuring that lever alone.
    #[must_use]
    pub fn only(lever: Lever) -> Self {
        let mut options = Self {
            recompress_images: false,
            remove_unreferenced: false,
            object_streams: false,
            ..Self::default()
        };
        match lever {
            Lever::Images => options.recompress_images = true,
            Lever::Unreferenced => options.remove_unreferenced = true,
            Lever::ObjectStreams => options.object_streams = true,
        }
        options
    }
}

/// The levers this module can run, in the order they are applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lever {
    /// Recompress and downsample embedded pictures.
    Images,
    /// Drop objects nothing refers to.
    Unreferenced,
    /// Write object streams and a cross-reference stream.
    ObjectStreams,
}

impl Lever {
    /// Every lever, in the order the combined pass runs them.
    pub const ALL: [Lever; 3] = [Lever::Images, Lever::Unreferenced, Lever::ObjectStreams];

    /// Short name used in reports and logs.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Lever::Images => "images",
            Lever::Unreferenced => "unreferenced objects",
            Lever::ObjectStreams => "object streams",
        }
    }
}

/// Why a compression pass did not produce a file.
///
/// Every variant means the input file was left untouched.
#[derive(Debug, thiserror::Error)]
pub enum CompressError {
    /// Reading the input failed.
    #[error("could not read file: {0}")]
    Io(#[from] std::io::Error),
    /// The input is not a PDF this module can parse.
    #[error("could not read the PDF: {0}")]
    Parse(String),
    /// Writing the output failed.
    #[error("could not write the file: {0}")]
    Write(String),
    /// The document is encrypted, so its streams cannot be rewritten safely.
    #[error("this PDF is password protected, so it cannot be compressed here")]
    Encrypted,
    /// The smaller file did not match the original, so it was thrown away.
    #[error("the result did not match the original ({0}), so nothing was changed")]
    Verification(String),
    /// A copy of the output could not be kept, so nothing was written.
    #[error("{0}")]
    Backup(#[from] crate::safety::BackupError),
    /// No combination of levers made the file smaller.
    #[error("this file is already about as small as it can be made ({0} bytes); nothing was changed")]
    NoGain(u64),
}

/// What happened to one embedded picture.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageAction {
    /// Recompressed at the same pixel size.
    Recompressed,
    /// Downsampled and recompressed.
    Downsampled,
    /// Left exactly as it was, with the reason.
    Kept(String),
}

/// One picture's before and after.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ImageReport {
    /// Object number in the PDF, as `"12 0 R"`.
    pub object: String,
    /// Width in pixels before.
    pub width_before: u32,
    /// Height in pixels before.
    pub height_before: u32,
    /// Width in pixels after.
    pub width_after: u32,
    /// Height in pixels after.
    pub height_after: u32,
    /// Pixels per inch the picture carried on the page, before.
    pub dpi_before: f32,
    /// Pixels per inch the picture carries on the page, after.
    pub dpi_after: f32,
    /// Stream bytes before.
    pub bytes_before: u64,
    /// Stream bytes after.
    pub bytes_after: u64,
    /// What was done.
    pub action: ImageAction,
}

/// One lever's effect on the file size.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LeverReport {
    /// Lever name.
    pub lever: String,
    /// File size after this lever inside the combined run, in bytes.
    pub bytes_after: u64,
    /// What the lever did, in one line.
    pub detail: String,
}

/// The result of one compression pass.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CompressReport {
    /// Input size in bytes.
    pub original_bytes: u64,
    /// Size of the same document written back with no lever at all. The honest
    /// baseline: a rewrite alone can grow a file that already used object streams.
    pub rewritten_bytes: u64,
    /// Output size in bytes.
    pub output_bytes: u64,
    /// Bytes saved, input minus output.
    pub saved_bytes: u64,
    /// Pages in the document, before and after; equal by construction.
    pub pages: usize,
    /// Per-lever sizes.
    pub levers: Vec<LeverReport>,
    /// Per-picture detail.
    pub images: Vec<ImageReport>,
    /// Pictures left alone, with the reason.
    pub images_kept: usize,
}

impl CompressReport {
    /// Share of the input that was saved, 0 to 100.
    #[must_use]
    pub fn reduction_percent(&self) -> f32 {
        if self.original_bytes == 0 {
            return 0.0;
        }
        let saved = self.original_bytes.saturating_sub(self.output_bytes);
        (saved as f64 / self.original_bytes as f64 * 100.0) as f32
    }
}

/// Compresses the PDF at `input` and writes the result to `output`.
///
/// `output` may be the same path as `input`: the new file is built in memory and
/// only reaches the disk once it has been measured and checked.
///
/// # Errors
///
/// Returns [`CompressError::Encrypted`] for a password-protected file,
/// [`CompressError::Verification`] if the smaller file does not match the
/// original, and [`CompressError::NoGain`] when no lever made it smaller. In every
/// one of those cases `output` is not written and `input` is not touched.
pub fn compress_file(
    input: &Path,
    output: &Path,
    options: &CompressOptions,
) -> Result<CompressReport, CompressError> {
    let bytes = std::fs::read(input)?;
    let (result, report) = compress_bytes(&bytes, options)?;
    // `output` may be the input itself; the version store copies whatever is there
    // aside before the smaller file takes its place.
    crate::safety::replace_file(output, &result)?;
    Ok(report)
}

/// What a compression pass did to the file, as the sheet reports it.
///
/// The sizes here are measured on disk, before and after, so the readout cannot
/// claim a saving the file does not have. `report` carries the engine's own
/// per-lever and per-picture detail for anything that wants more than the summary.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CompressOutcome {
    /// The file that was read.
    pub input: String,
    /// The file that was written.
    pub output: String,
    /// Size of the file on disk before the pass, in bytes.
    pub before_bytes: u64,
    /// Size of the file on disk after the pass, in bytes.
    pub after_bytes: u64,
    /// Bytes saved on disk: `before_bytes - after_bytes`, never below zero.
    pub saved_bytes: u64,
    /// Share saved, 0 to 100, rounded down so it never overstates the gain.
    pub saved_percent: u32,
    /// Whether the file on disk is actually smaller than it was.
    pub shrank: bool,
    /// One plain sentence about the pass, built from the two sizes on disk.
    ///
    /// It says "barely smaller" rather than dressing up a token saving as a win.
    pub summary: String,
    /// Pages in the document; equal before and after by construction.
    pub pages: usize,
    /// The version the original was kept as before anything was written.
    ///
    /// `None` when a copy was already kept in this session, which is what happens
    /// when the sheet compresses the same file twice.
    pub snapshot: Option<Version>,
    /// What actually changed, one line per lever, ready to show as-is.
    pub changes: Vec<String>,
    /// The engine's detail: per-lever sizes and per-picture actions.
    pub report: CompressReport,
}

/// One plain sentence about a pass, built from the two sizes on disk.
///
/// A saving under [`MEANINGFUL_SAVING_PERCENT`] is reported as "barely smaller", and a
/// file that did not shrink at all says so: the sheet shows this string as it is.
#[must_use]
pub fn summarize(before: u64, after: u64, percent: u32, shrank: bool) -> String {
    if !shrank {
        return format!("the file did not get smaller: {before} bytes in, {after} bytes out");
    }
    if percent < MEANINGFUL_SAVING_PERCENT {
        format!("barely smaller: {before} bytes to {after} bytes ({percent}%)")
    } else {
        format!("smaller: {before} bytes to {after} bytes ({percent}% less)")
    }
}

/// Turns a [`CompressReport`] into the lines the sheet shows under "what changed".
///
/// One line per lever, in the order they ran, taken from what the engine measured.
/// No lever is credited with anything it did not do, and the per-picture detail stays
/// in [`CompressReport::images`] for anything that wants it.
#[must_use]
pub fn describe_changes(report: &CompressReport) -> Vec<String> {
    let mut changes: Vec<String> = report
        .levers
        .iter()
        .map(|lever| format!("{}: {}", lever.lever, lever.detail))
        .collect();
    if changes.is_empty() {
        changes.push("nothing was changed".to_string());
    }
    changes
}

/// Compresses `input` into `output`, keeping the original as a version first.
///
/// This is the call the compress sheet makes. [`compress_file`] writes the result and
/// guards only the file it replaces; this wrapper also keeps a copy of the *input*
/// before anything is written, so the original is recoverable from the version store
/// even when `output` is a new path. A snapshot that cannot be taken stops the pass:
/// a smaller file is never worth an unrecoverable one.
///
/// # Errors
///
/// Returns [`CompressError::Backup`] when the copy of the original cannot be kept, in
/// which case nothing is read, written or changed. The rest are [`compress_file`]'s.
pub fn compress_document(
    input: &Path,
    output: &Path,
    options: &CompressOptions,
) -> Result<CompressOutcome, CompressError> {
    let snapshot = crate::safety::guard(input)?;
    let before_bytes = std::fs::metadata(input)?.len();
    let report = compress_file(input, output, options)?;
    let after_bytes = std::fs::metadata(output)?.len();
    let saved_bytes = before_bytes.saturating_sub(after_bytes);
    // Rounded down and capped at 100, so the readout never overstates the gain.
    let saved_percent = u32::try_from(saved_bytes.saturating_mul(100) / before_bytes.max(1))
        .map_or(100, |percent| percent.min(100));
    let shrank = after_bytes < before_bytes;
    let summary = summarize(before_bytes, after_bytes, saved_percent, shrank);
    let changes = describe_changes(&report);
    Ok(CompressOutcome {
        input: input.display().to_string(),
        output: output.display().to_string(),
        before_bytes,
        after_bytes,
        saved_bytes,
        saved_percent,
        shrank,
        summary,
        pages: report.pages,
        snapshot,
        changes,
        report,
    })
}

/// Compresses `input` in memory and hands back the new bytes with the report.
///
/// # Errors
///
/// As [`compress_file`].
#[allow(clippy::too_many_lines)]
pub fn compress_bytes(
    input: &[u8],
    options: &CompressOptions,
) -> Result<(Vec<u8>, CompressReport), CompressError> {
    let original_bytes = input.len() as u64;

    let baseline = parse(input)?;
    if baseline.trailer.has(b"Encrypt") {
        return Err(CompressError::Encrypted);
    }
    let before = Snapshot::take(&baseline);
    let pages = before.pages;

    // A rewrite with every lever off is the control: it shows what the object
    // graph alone costs before any lever is given credit.
    let rewritten_bytes = measure(&baseline, &CompressOptions {
        recompress_images: false,
        remove_unreferenced: false,
        object_streams: false,
        ..*options
    })?;

    let mut doc = parse(input)?;
    let mut levers = Vec::new();
    let mut images = Vec::new();
    let mut images_kept = 0;
    for lever in Lever::ALL {
        let detail = match lever {
            Lever::Images => {
                let outcome = recompress_images(&mut doc, options)?;
                images = outcome.reports;
                images_kept = outcome.kept;
                outcome.detail
            }
            other => apply_lever(&mut doc, other, options)?,
        };
        let size = measure(&doc, options)?;
        levers.push(LeverReport {
            lever: lever.name().to_string(),
            bytes_after: size,
            detail,
        });
    }

    let result = save(&mut doc, options.object_streams)?;
    let after = Snapshot::take(&doc);
    before.compare(&after)?;

    let output_bytes = result.len() as u64;
    if output_bytes >= original_bytes {
        return Err(CompressError::NoGain(original_bytes));
    }

    Ok((
        result,
        CompressReport {
            original_bytes,
            rewritten_bytes,
            output_bytes,
            saved_bytes: original_bytes - output_bytes,
            pages,
            levers,
            images,
            images_kept,
        },
    ))
}

/// Size of the file with each lever applied on its own, from a clean parse.
///
/// This is the measurement that tells one lever's share from another's; the
/// combined run in [`compress_bytes`] only reports the size after each stage.
///
/// # Errors
///
/// As [`compress_bytes`].
pub fn measure_alone(
    input: &[u8],
    options: &CompressOptions,
) -> Result<Vec<LeverMeasure>, CompressError> {
    let mut out = Vec::new();
    for lever in Lever::ALL {
        let mut doc = parse(input)?;
        apply_lever(&mut doc, lever, options)?;
        out.push(LeverMeasure {
            lever,
            bytes: measure(&doc, options)?,
        });
    }
    Ok(out)
}

/// One lever's size on its own.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct LeverMeasure {
    /// Which lever.
    pub lever: Lever,
    /// File size with only this lever applied, in bytes.
    pub bytes: u64,
}

fn parse(bytes: &[u8]) -> Result<Document, CompressError> {
    Document::load_mem(bytes).map_err(|err| CompressError::Parse(err.to_string()))
}

fn save(doc: &mut Document, object_streams: bool) -> Result<Vec<u8>, CompressError> {
    let mut out = Vec::new();
    let options = SaveOptions::builder()
        .use_object_streams(object_streams)
        .use_xref_streams(object_streams)
        .build();
    doc.save_with_options(&mut out, options)
        .map_err(|err| CompressError::Write(err.to_string()))?;
    Ok(out)
}

fn measure(doc: &Document, options: &CompressOptions) -> Result<u64, CompressError> {
    let mut copy = doc.clone();
    Ok(save(&mut copy, options.object_streams)?.len() as u64)
}

fn apply_lever(
    doc: &mut Document,
    lever: Lever,
    options: &CompressOptions,
) -> Result<String, CompressError> {
    match lever {
        Lever::Images => {
            let outcome = recompress_images(doc, options)?;
            Ok(outcome.detail)
        }
        Lever::Unreferenced => {
            if !options.remove_unreferenced {
                return Ok("off".to_string());
            }
            let removed = remove_unreferenced(doc);
            Ok(format!("{removed} objects removed"))
        }
        Lever::ObjectStreams => {
            if options.object_streams {
                Ok("written on".to_string())
            } else {
                Ok("off".to_string())
            }
        }
    }
}

/// Everything about a document that must survive a compression pass.
///
/// Compared before and after; any difference refuses the output. Page boxes,
/// annotations, form fields and fonts are what a reader would notice going
/// missing, and what a careless sweep of unreferenced objects would take with it.
///
/// The version store in [`crate::safety`] compares the same facts when it puts a
/// kept copy back, so a restore is checked exactly the way a compression pass is.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    pages: usize,
    boxes: Vec<(u32, Vec<String>, Vec<String>, i64)>,
    annotations: Vec<usize>,
    form_fields: usize,
    fonts: usize,
    images: usize,
}

impl Snapshot {
    /// Reads the structure of a document held in memory.
    ///
    /// # Errors
    ///
    /// Returns a message when the bytes are not a PDF this crate can parse.
    pub fn of_bytes(bytes: &[u8]) -> Result<Self, String> {
        let doc = parse(bytes).map_err(|err| err.to_string())?;
        Ok(Self::take(&doc))
    }

    /// Pages in the document this snapshot was taken of.
    #[must_use]
    pub fn pages(&self) -> usize {
        self.pages
    }

    /// One line saying what this document holds, for a report or a message.
    #[must_use]
    pub fn summary(&self) -> String {
        let annotations: usize = self.annotations.iter().sum();
        format!(
            "{} page(s), {annotations} annotation(s), {} form field(s), {} font(s), {} picture(s)",
            self.pages, self.form_fields, self.fonts, self.images
        )
    }

    /// The first difference between two documents' structure, or `None` when
    /// they agree on everything a reader would notice.
    #[must_use]
    pub fn difference(&self, other: &Self) -> Option<String> {
        if self.pages != other.pages {
            return Some(format!("page count {} became {}", self.pages, other.pages));
        }
        if self.boxes != other.boxes {
            return Some("a page box or rotation changed".to_string());
        }
        if self.annotations != other.annotations {
            return Some("the annotations on a page changed".to_string());
        }
        if self.form_fields != other.form_fields {
            return Some("the form fields changed".to_string());
        }
        if self.fonts != other.fonts {
            return Some("a page lost a font".to_string());
        }
        if self.images != other.images {
            return Some(format!("{} pictures became {}", self.images, other.images));
        }
        None
    }

    /// Reads the structure of an open document.
    #[must_use]
    pub fn take(doc: &Document) -> Self {
        let pages = doc.get_pages();
        let mut boxes = Vec::new();
        let mut annotations = Vec::new();
        let mut fonts = 0;
        for (number, page_id) in &pages {
            let media = page_box(doc, *page_id, b"MediaBox");
            let crop = page_box(doc, *page_id, b"CropBox");
            let rotate = doc
                .get_object(*page_id)
                .ok()
                .and_then(|object| object.as_dict().ok())
                .and_then(|dict| dict.get(b"Rotate").ok())
                .and_then(|object| object.as_i64().ok())
                .unwrap_or(0);
            boxes.push((*number, media, crop, rotate));
            annotations.push(doc.get_page_annotations(*page_id).map_or(0, |list| list.len()));
            if let Some(dict) = page_resources(doc, *page_id) {
                if let Ok(font_dict) = resolve_dict(doc, dict, b"Font") {
                    fonts += font_dict.len();
                }
            }
        }
        let images = doc
            .objects
            .values()
            .filter(|object| is_image_stream(object))
            .count();
        Self {
            pages: pages.len(),
            boxes,
            annotations,
            form_fields: form_field_count(doc),
            fonts,
            images,
        }
    }

    fn compare(&self, other: &Self) -> Result<(), CompressError> {
        match self.difference(other) {
            None => Ok(()),
            Some(problem) => Err(CompressError::Verification(problem)),
        }
    }
}

fn page_box(doc: &Document, page_id: ObjectId, key: &[u8]) -> Vec<String> {
    let mut current = Some(page_id);
    let mut depth = 0;
    while let Some(id) = current {
        depth += 1;
        if depth > 32 {
            break;
        }
        let Ok(dict) = doc.get_object(id).and_then(Object::as_dict) else {
            break;
        };
        if let Ok(value) = dict.get(key).and_then(|object| doc.dereference(object)) {
            if let Object::Array(items) = value.1 {
                return items
                    .iter()
                    .map(|item| match doc.dereference(item) {
                        Ok((_, Object::Integer(value))) => value.to_string(),
                        Ok((_, Object::Real(value))) => format!("{value:.4}"),
                        _ => "?".to_string(),
                    })
                    .collect();
            }
        }
        current = dict
            .get(b"Parent")
            .ok()
            .and_then(|object| object.as_reference().ok());
    }
    Vec::new()
}

fn form_field_count(doc: &Document) -> usize {
    let Some(root) = doc
        .trailer
        .get(b"Root")
        .ok()
        .and_then(|object| object.as_reference().ok())
    else {
        return 0;
    };
    let Ok(catalog) = doc.get_object(root).and_then(Object::as_dict) else {
        return 0;
    };
    let Ok(ac_form) = resolve_dict(doc, catalog, b"AcroForm") else {
        return 0;
    };
    let Ok(fields) = ac_form.get(b"Fields").and_then(|object| doc.dereference(object)) else {
        return 0;
    };
    match fields.1 {
        Object::Array(items) => count_fields(doc, items, 0),
        _ => 0,
    }
}

fn count_fields(doc: &Document, items: &[Object], depth: u32) -> usize {
    if depth > 32 {
        return 0;
    }
    let mut total = 0;
    for item in items {
        let Ok((_, object)) = doc.dereference(item) else {
            continue;
        };
        total += 1;
        if let Ok(dict) = object.as_dict() {
            if let Ok(kids) = dict.get(b"Kids").and_then(|kids| doc.dereference(kids)) {
                if let Object::Array(kids) = kids.1 {
                    total += count_fields(doc, kids, depth + 1);
                }
            }
        }
    }
    total
}

/// What the image lever did, for the report.
struct ImagePass {
    reports: Vec<ImageReport>,
    kept: usize,
    detail: String,
}

/// Decoded picture samples, at the channel count the PDF declared.
enum Samples {
    Rgb(RgbImage),
    Gray(image::GrayImage),
}

impl Samples {
    fn dimensions(&self) -> (u32, u32) {
        match self {
            Samples::Rgb(image) => image.dimensions(),
            Samples::Gray(image) => image.dimensions(),
        }
    }
}

/// Decodes, downsamples and re-encodes every picture in `doc` that can take it.
///
/// A picture is left untouched when its colour space, bit depth or mask makes
/// rewriting it risky, when the result would not be meaningfully smaller, or when
/// nothing says how large it is drawn on the page.
fn recompress_images(
    doc: &mut Document,
    options: &CompressOptions,
) -> Result<ImagePass, CompressError> {
    if !options.recompress_images {
        return Ok(ImagePass {
            reports: Vec::new(),
            kept: 0,
            detail: "off".to_string(),
        });
    }

    let placements = image_placements(doc);
    let masks = mask_targets(doc);
    let targets: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, object)| is_image_stream(object))
        .map(|(id, _)| *id)
        .collect();

    let mut reports = Vec::new();
    let mut kept = 0;
    let mut downsampled = 0;
    let mut recompressed = 0;

    for id in targets {
        if masks.contains(&id) {
            // A transparency or stencil mask is sampled by another picture and
            // has to keep the same pixel size as it; handled with its base image
            // or not at all.
            kept += 1;
            continue;
        }
        let Some(stream) = doc
            .get_object(id)
            .ok()
            .and_then(|object| object.as_stream().ok())
            .cloned()
        else {
            continue;
        };
        let bytes_before = stream.content.len();
        let Some((width_before, height_before)) = image_size(&stream.dict) else {
            kept += 1;
            continue;
        };
        let dpi_before = placements.get(&id).copied().unwrap_or(0.0);

        let outcome = rewrite_one(&stream, bytes_before, dpi_before, options);
        let (new_stream, samples, action, _reason) = match outcome {
            Ok(done) => done,
            Err(reason) => {
                kept += 1;
                reports.push(ImageReport {
                    object: object_label(id),
                    width_before,
                    height_before,
                    width_after: width_before,
                    height_after: height_before,
                    dpi_before,
                    dpi_after: dpi_before,
                    bytes_before: bytes_before as u64,
                    bytes_after: bytes_before as u64,
                    action: ImageAction::Kept(reason),
                });
                continue;
            }
        };
        let (width_after, height_after) = samples;
        let bytes_after = new_stream.content.len();
        let dpi_after = if dpi_before > 0.0 {
            dpi_before * (width_after as f32 / width_before as f32)
        } else {
            0.0
        };
        if matches!(action, ImageAction::Downsampled) {
            downsampled += 1;
        } else {
            recompressed += 1;
        }
        reports.push(ImageReport {
            object: object_label(id),
            width_before,
            height_before,
            width_after,
            height_after,
            dpi_before,
            dpi_after,
            bytes_before: bytes_before as u64,
            bytes_after: bytes_after as u64,
            action,
        });
        if let Ok(Object::Stream(target)) = doc.get_object_mut(id) {
            *target = new_stream;
        }
    }

    let detail = format!(
        "{downsampled} downsampled, {recompressed} recompressed, {kept} left alone"
    );
    Ok(ImagePass {
        reports,
        kept,
        detail,
    })
}

/// Rewrites one image stream, or explains why it was left alone.
#[allow(clippy::type_complexity)]
fn rewrite_one(
    stream: &Stream,
    bytes_before: usize,
    dpi_before: f32,
    options: &CompressOptions,
) -> Result<(Stream, (u32, u32), ImageAction, ()), String> {
    if bytes_before < MIN_IMAGE_BYTES {
        return Err("already small".to_string());
    }
    let dict = &stream.dict;
    if flag(dict, b"ImageMask") {
        return Err("stencil mask".to_string());
    }
    if dict.has(b"SMask") {
        return Err("has a transparency mask".to_string());
    }
    if dict.has(b"Mask") {
        return Err("has a mask".to_string());
    }
    if dict.has(b"Decode") {
        return Err("has a decode array".to_string());
    }
    if dict.has(b"Alternates") {
        return Err("has alternate images".to_string());
    }
    let bits = dict
        .get(b"BitsPerComponent")
        .ok()
        .and_then(|object| object.as_i64().ok())
        .unwrap_or(8);
    if bits != 8 {
        return Err(format!("{bits}-bit samples"));
    }
    let filters = stream_filters(dict);
    let encoded_as = match filters.as_slice() {
        [] => Encoding::Raw,
        [filter] if filter.as_slice() == b"DCTDecode" || filter.as_slice() == b"DCT" => {
            Encoding::Jpeg
        }
        [filter] if filter.as_slice() == b"FlateDecode" || filter.as_slice() == b"Fl" => {
            Encoding::Flate
        }
        other => {
            return Err(format!(
                "uses {}",
                other
                    .first()
                    .map_or("an unknown filter".to_string(), |filter| {
                        String::from_utf8_lossy(filter).to_string()
                    })
            ))
        }
    };

    let channels = declared_channels(dict).ok_or_else(|| "colour space not supported".to_string())?;

    let samples = match encoded_as {
        Encoding::Jpeg => decode_jpeg(&stream.content)?,
        Encoding::Flate | Encoding::Raw => decode_samples(stream, channels)?,
    };

    let (width_before, height_before) = samples.dimensions();
    if width_before == 0 || height_before == 0 {
        return Err("empty picture".to_string());
    }

    // The colour space has to describe the samples we are about to write. A
    // three-channel JPEG read back from a grey image is the one mismatch we can
    // repair, because both are unambiguous device spaces.
    let mut colorspace = dict.get(b"ColorSpace").ok().cloned();
    let sample_channels = match &samples {
        Samples::Rgb(_) => 3,
        Samples::Gray(_) => 1,
    };
    if sample_channels != channels {
        let device_gray = is_device(dict.get(b"ColorSpace").ok(), b"DeviceGray");
        if sample_channels == 3 && device_gray {
            colorspace = Some(Object::Name(b"DeviceRGB".to_vec()));
        } else {
            return Err("colour space not supported".to_string());
        }
    }

    let mut scale = 1.0_f32;
    if dpi_before > 0.0 && options.max_image_dpi > 0.0 {
        scale = (options.max_image_dpi / dpi_before).min(1.0);
    }
    let downsampling = scale < MIN_DOWNSAMPLE_RATIO;
    let (width_after, height_after) = if downsampling {
        let width = ((width_before as f32 * scale).round() as u32).max(1);
        let height = ((height_before as f32 * scale).round() as u32).max(1);
        (width, height)
    } else {
        (width_before, height_before)
    };

    let encoded = match samples {
        Samples::Rgb(image) => {
            let image = if downsampling {
                image::imageops::thumbnail(&image, width_after, height_after)
            } else {
                image
            };
            encode_jpeg(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgb8,
                options.image_quality,
            )?
        }
        Samples::Gray(image) => {
            let image = if downsampling {
                image::imageops::thumbnail(&image, width_after, height_after)
            } else {
                image
            };
            encode_jpeg(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::L8,
                options.image_quality,
            )?
        }
    };

    if encoded.len() as f32 >= bytes_before as f32 * MIN_IMAGE_GAIN {
        return Err("not smaller".to_string());
    }

    let mut new_stream = stream.clone();
    new_stream.dict.remove(b"DecodeParms");
    new_stream.dict.remove(b"Filter");
    new_stream.dict.set("Filter", "DCTDecode");
    new_stream
        .dict
        .set("Width", i64::from(width_after));
    new_stream
        .dict
        .set("Height", i64::from(height_after));
    new_stream.dict.set("BitsPerComponent", 8_i64);
    match colorspace {
        Some(value) => {
            new_stream.dict.set("ColorSpace", value);
        }
        None => {
            new_stream.dict.remove(b"ColorSpace");
        }
    }
    new_stream.set_content(encoded);

    let action = if downsampling {
        ImageAction::Downsampled
    } else {
        ImageAction::Recompressed
    };
    Ok((
        new_stream,
        (width_after, height_after),
        action,
        (),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Jpeg,
    Flate,
    Raw,
}

fn decode_jpeg(data: &[u8]) -> Result<Samples, String> {
    let decoder = JpegDecoder::new(Cursor::new(data)).map_err(|_| "could not read JPEG".to_string())?;
    let decoded =
        image::DynamicImage::from_decoder(decoder).map_err(|_| "could not read JPEG".to_string())?;
    match decoded {
        image::DynamicImage::ImageLuma8(gray) => Ok(Samples::Gray(gray)),
        image::DynamicImage::ImageRgb8(rgb) => Ok(Samples::Rgb(rgb)),
        image::DynamicImage::ImageLuma16(_) | image::DynamicImage::ImageRgb16(_) => {
            Err("16-bit samples".to_string())
        }
        other => Ok(Samples::Rgb(other.to_rgb8())),
    }
}

fn decode_samples(stream: &Stream, channels: u8) -> Result<Samples, String> {
    let data = if matches!(stream_filters(&stream.dict).as_slice(), []) {
        stream.content.clone()
    } else {
        stream
            .decompressed_content()
            .map_err(|_| "could not decode the picture".to_string())?
    };
    let (width, height) = image_size(&stream.dict).ok_or_else(|| "no size".to_string())?;
    let expected = width as usize * height as usize * channels as usize;
    let data = match predictor(&stream.dict) {
        Some((predictor, colors, columns)) => {
            undo_predictor(&data, predictor, colors, columns, channels, height)?
        }
        None => data,
    };
    if data.len() != expected {
        return Err("unexpected sample count".to_string());
    }
    if channels == 1 {
        let image = image::GrayImage::from_raw(width, height, data)
            .ok_or_else(|| "bad grey picture".to_string())?;
        Ok(Samples::Gray(image))
    } else {
        let image = RgbImage::from_raw(width, height, data)
            .ok_or_else(|| "bad colour picture".to_string())?;
        Ok(Samples::Rgb(image))
    }
}

fn encode_jpeg(
    data: &[u8],
    width: u32,
    height: u32,
    color: ExtendedColorType,
    quality: u8,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    encoder
        .write_image(data, width, height, color)
        .map_err(|_| "could not encode JPEG".to_string())?;
    Ok(out)
}

fn image_size(dict: &Dictionary) -> Option<(u32, u32)> {
    let width = dict.get(b"Width").ok()?.as_i64().ok()?;
    let height = dict.get(b"Height").ok()?.as_i64().ok()?;
    if width <= 0 || height <= 0 {
        return None;
    }
    Some((u32::try_from(width).ok()?, u32::try_from(height).ok()?))
}

fn is_image_stream(object: &Object) -> bool {
    object.as_stream().is_ok_and(|stream| {
        stream
            .dict
            .get(b"Subtype")
            .is_ok_and(|value| value.as_name().is_ok_and(|name| name == b"Image"))
    })
}

fn object_label(id: ObjectId) -> String {
    format!("{} {} R", id.0, id.1)
}

fn flag(dict: &Dictionary, key: &[u8]) -> bool {
    dict.get(key)
        .is_ok_and(|value| value.as_bool().is_ok_and(|flag| flag))
}

fn stream_filters(dict: &Dictionary) -> Vec<Vec<u8>> {
    match dict.get(b"Filter") {
        Ok(Object::Name(name)) => vec![name.clone()],
        Ok(Object::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_name().ok().map(<[u8]>::to_vec))
            .collect(),
        _ => Vec::new(),
    }
}

fn declared_channels(dict: &Dictionary) -> Option<u8> {
    let colorspace = dict.get(b"ColorSpace").ok()?;
    channels_of(colorspace)
}

fn channels_of(colorspace: &Object) -> Option<u8> {
    match colorspace {
        Object::Name(name) => match name.as_slice() {
            b"DeviceRGB" | b"RGB" => Some(3),
            b"DeviceGray" | b"G" => Some(1),
            _ => None,
        },
        Object::Array(items) => {
            let family = items.first()?.as_name().ok()?;
            if family != b"ICCBased" {
                return None;
            }
            let profile = items.get(1)?;
            let dict = profile.as_dict().ok()?;
            u8::try_from(dict.get(b"N").ok()?.as_i64().ok()?).ok()
        }
        _ => None,
    }
}

fn is_device(value: Option<&Object>, name: &[u8]) -> bool {
    value.is_some_and(|value| value.as_name().is_ok_and(|actual| actual == name))
}

fn predictor(dict: &Dictionary) -> Option<(i64, u8, usize)> {
    let parms = dict.get(b"DecodeParms").ok()?;
    let parms = match parms {
        Object::Array(items) => items.first()?,
        other => other,
    };
    let dict = parms.as_dict().ok()?;
    let predictor = dict.get(b"Predictor").ok()?.as_i64().ok()?;
    if predictor <= 1 {
        return None;
    }
    let colors = u8::try_from(dict.get(b"Colors").ok().and_then(|v| v.as_i64().ok()).unwrap_or(1)).ok()?;
    let columns = usize::try_from(
        dict.get(b"Columns")
            .ok()
            .and_then(|v| v.as_i64().ok())
            .unwrap_or(1),
    )
    .ok()?;
    Some((predictor, colors, columns))
}

/// Reverses a PNG or TIFF predictor so the samples can be read as plain bytes.
fn undo_predictor(
    data: &[u8],
    predictor: i64,
    colors: u8,
    columns: usize,
    channels: u8,
    height: u32,
) -> Result<Vec<u8>, String> {
    let channels = usize::from(channels);
    let bpp = colors.max(1) as usize * channels / usize::from(channels);
    let bpp = bpp.max(1);
    match predictor {
        2 => {
            // TIFF predictor 2: each sample is stored as a difference from the
            // sample `colors` before it on the same row.
            let mut out = data.to_vec();
            let row_len = columns * channels;
            for row in out.chunks_mut(row_len) {
                for index in colors as usize..row.len() {
                    row[index] = row[index].wrapping_add(row[index - colors as usize]);
                }
            }
            Ok(out)
        }
        10..=15 => {
            // PNG predictors: every row starts with a filter byte.
            let row_len = columns * channels;
            let mut out = Vec::with_capacity(row_len * height as usize);
            let mut previous = vec![0_u8; row_len];
            let mut current = vec![0_u8; row_len];
            let mut offset = 0;
            for _ in 0..height {
                let filter = *data.get(offset).ok_or_else(|| "short predictor data".to_string())?;
                offset += 1;
                let row = data
                    .get(offset..offset + row_len)
                    .ok_or_else(|| "short predictor data".to_string())?;
                offset += row_len;
                for index in 0..row_len {
                    let left = if index >= bpp { current[index - bpp] } else { 0 };
                    let up = previous[index];
                    let up_left = if index >= bpp { previous[index - bpp] } else { 0 };
                    current[index] = match filter {
                        0 => row[index],
                        1 => row[index].wrapping_add(left),
                        2 => row[index].wrapping_add(up),
                        3 => row[index].wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8),
                        4 => row[index].wrapping_add(paeth(left, up, up_left)),
                        _ => return Err("unknown predictor".to_string()),
                    };
                }
                out.extend_from_slice(&current);
                std::mem::swap(&mut previous, &mut current);
            }
            Ok(out)
        }
        _ => Err("unknown predictor".to_string()),
    }
}

fn paeth(left: u8, up: u8, up_left: u8) -> u8 {
    let p = i32::from(left) + i32::from(up) - i32::from(up_left);
    let pa = (p - i32::from(left)).abs();
    let pb = (p - i32::from(up)).abs();
    let pc = (p - i32::from(up_left)).abs();
    if pa <= pb && pa <= pc {
        left
    } else if pb <= pc {
        up
    } else {
        up_left
    }
}

/// Every image that another image names as its `/SMask` or `/Mask`.
fn mask_targets(doc: &Document) -> BTreeSet<ObjectId> {
    let mut masks = BTreeSet::new();
    for object in doc.objects.values() {
        let Some(stream) = object.as_stream().ok() else {
            continue;
        };
        if !is_image_stream(object) {
            continue;
        }
        for key in [b"SMask".as_slice(), b"Mask".as_slice()] {
            if let Ok(value) = stream.dict.get(key) {
                if let Ok(id) = value.as_reference() {
                    masks.insert(id);
                }
            }
        }
    }
    masks
}

/// How many pixels per inch each picture carries where it is drawn.
///
/// The value recorded per picture is the *lowest* of its placements, which is the
/// one drawn largest on the page: keeping that one sharp keeps every other use of
/// the same picture sharp too. A picture with no placement found (drawn only from
/// a pattern or an annotation appearance) is absent from the map and is never
/// downsampled, because nothing says how much detail it needs.
fn image_placements(doc: &Document) -> BTreeMap<ObjectId, f32> {
    let mut scanner = PlacementScanner {
        doc,
        dpi: BTreeMap::new(),
    };
    for (_, page_id) in doc.get_pages() {
        let resources = page_resources(doc, page_id);
        let content = doc.get_page_content(page_id);
        scanner.scan(&content, resources, IDENTITY, 0);
    }
    scanner.dpi
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

struct PlacementScanner<'a> {
    doc: &'a Document,
    dpi: BTreeMap<ObjectId, f32>,
}

impl<'a> PlacementScanner<'a> {
    fn scan(
        &mut self,
        data: &[u8],
        resources: Option<&'a Dictionary>,
        start: [f32; 6],
        depth: u8,
    ) {
        if depth > MAX_FORM_DEPTH {
            return;
        }
        let mut ctm = start;
        let mut stack: Vec<[f32; 6]> = Vec::new();
        let mut operands: Vec<Token> = Vec::new();
        let mut cursor = 0;
        while let Some(token) = next_token(data, &mut cursor) {
            let operator = match token {
                Token::Op(operator) => operator,
                other => {
                    operands.push(other);
                    continue;
                }
            };
            match operator.as_str() {
                "q" => stack.push(ctm),
                "Q" => {
                    if let Some(previous) = stack.pop() {
                        ctm = previous;
                    }
                }
                "cm" => {
                    if let Some(matrix) = numbers(&operands) {
                        ctm = concat(matrix, ctm);
                    }
                }
                "Do" => {
                    if let Some(Token::Name(name)) = operands.last() {
                        self.draw(resources, name, ctm, depth);
                    }
                }
                "BI" => skip_inline_image(data, &mut cursor),
                _ => {}
            }
            operands.clear();
        }
    }

    fn draw(
        &mut self,
        resources: Option<&'a Dictionary>,
        name: &[u8],
        ctm: [f32; 6],
        depth: u8,
    ) {
        let Some(resources) = resources else {
            return;
        };
        let Some(xobjects) = resources
            .get(b"XObject")
            .ok()
            .and_then(|object| self.doc.dereference(object).ok())
            .and_then(|(_, object)| object.as_dict().ok())
        else {
            return;
        };
        let Some(id) = xobjects.get(name).ok().and_then(|v| v.as_reference().ok()) else {
            return;
        };
        let Some(object) = self.doc.get_object(id).ok() else {
            return;
        };
        let Some(stream) = object.as_stream().ok() else {
            return;
        };

        if is_image_stream(object) {
            let Some((width, height)) = image_size(&stream.dict) else {
                return;
            };
            let scale_x = (ctm[0] * ctm[0] + ctm[1] * ctm[1]).sqrt();
            let scale_y = (ctm[2] * ctm[2] + ctm[3] * ctm[3]).sqrt();
            if scale_x < 0.01 || scale_y < 0.01 {
                return;
            }
            let dpi_x = width as f32 * 72.0 / scale_x;
            let dpi_y = height as f32 * 72.0 / scale_y;
            let dpi = dpi_x.min(dpi_y);
            let slot = self.dpi.entry(id).or_insert(dpi);
            if dpi < *slot {
                *slot = dpi;
            }
            return;
        }

        let is_form = stream
            .dict
            .get(b"Subtype")
            .is_ok_and(|value| value.as_name().is_ok_and(|name| name == b"Form"));
        if !is_form {
            return;
        }
        let Ok(content) = stream.decompressed_content() else {
            return;
        };
        let form_resources = stream
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|object| self.doc.dereference(object).ok())
            .and_then(|(_, object)| object.as_dict().ok())
            .or(Some(resources));
        let matrix = stream
            .dict
            .get(b"Matrix")
            .ok()
            .and_then(|object| object.as_array().ok())
            .and_then(|items| {
                let values: Vec<f32> = items
                    .iter()
                    .filter_map(|item| item.as_float().ok())
                    .collect();
                <[f32; 6]>::try_from(values.as_slice()).ok()
            })
            .unwrap_or(IDENTITY);
        self.scan(&content, form_resources, concat(matrix, ctm), depth + 1);
    }
}

/// One token of a content stream, reduced to what the placement scan needs.
#[derive(Debug, Clone)]
enum Token {
    Number(f32),
    Name(Vec<u8>),
    Op(String),
    Other,
}

fn numbers(operands: &[Token]) -> Option<[f32; 6]> {
    if operands.len() < 6 {
        return None;
    }
    let tail = &operands[operands.len() - 6..];
    let mut values = [0.0_f32; 6];
    for (slot, token) in values.iter_mut().zip(tail) {
        match token {
            Token::Number(value) => *slot = *value,
            _ => return None,
        }
    }
    Some(values)
}

/// `matrix` applied after `ctm`, as a reader composes them.
fn concat(matrix: [f32; 6], ctm: [f32; 6]) -> [f32; 6] {
    [
        matrix[0] * ctm[0] + matrix[1] * ctm[2],
        matrix[0] * ctm[1] + matrix[1] * ctm[3],
        matrix[2] * ctm[0] + matrix[3] * ctm[2],
        matrix[2] * ctm[1] + matrix[3] * ctm[3],
        matrix[4] * ctm[0] + matrix[5] * ctm[2] + ctm[4],
        matrix[4] * ctm[1] + matrix[5] * ctm[3] + ctm[5],
    ]
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | 0)
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn next_token(data: &[u8], cursor: &mut usize) -> Option<Token> {
    while *cursor < data.len() {
        let byte = data[*cursor];
        if is_space(byte) {
            *cursor += 1;
            continue;
        }
        if byte == b'%' {
            while *cursor < data.len() && data[*cursor] != b'\n' {
                *cursor += 1;
            }
            continue;
        }
        break;
    }
    if *cursor >= data.len() {
        return None;
    }
    let byte = data[*cursor];
    match byte {
        b'/' => {
            *cursor += 1;
            let start = *cursor;
            while *cursor < data.len() && !is_space(data[*cursor]) && !is_delimiter(data[*cursor]) {
                *cursor += 1;
            }
            Some(Token::Name(data[start..*cursor].to_vec()))
        }
        b'(' => {
            *cursor += 1;
            let mut depth = 1;
            while *cursor < data.len() && depth > 0 {
                match data[*cursor] {
                    b'\\' => *cursor += 1,
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                *cursor += 1;
            }
            Some(Token::Other)
        }
        b'<' => {
            if data.get(*cursor + 1) == Some(&b'<') {
                *cursor += 2;
            } else {
                *cursor += 1;
                while *cursor < data.len() && data[*cursor] != b'>' {
                    *cursor += 1;
                }
                *cursor += 1;
            }
            Some(Token::Other)
        }
        b'>' | b']' | b'}' | b')' => {
            *cursor += 1;
            if byte == b'>' && data.get(*cursor) == Some(&b'>') {
                *cursor += 1;
            }
            Some(Token::Other)
        }
        b'[' | b'{' => {
            *cursor += 1;
            Some(Token::Other)
        }
        _ => {
            let start = *cursor;
            while *cursor < data.len() && !is_space(data[*cursor]) && !is_delimiter(data[*cursor]) {
                *cursor += 1;
            }
            let word = &data[start..*cursor];
            let text = std::str::from_utf8(word).ok()?;
            match text.parse::<f32>() {
                Ok(value) => Some(Token::Number(value)),
                Err(_) => Some(Token::Op(text.to_string())),
            }
        }
    }
}

/// Steps over an inline image's binary payload so its bytes are not read as
/// operators.
fn skip_inline_image(data: &[u8], cursor: &mut usize) {
    // Find the `ID` that opens the payload, then the whitespace-delimited `EI`.
    while *cursor + 1 < data.len() {
        if data[*cursor] == b'I' && data[*cursor + 1] == b'D' {
            *cursor += 2;
            break;
        }
        *cursor += 1;
    }
    if *cursor < data.len() && is_space(data[*cursor]) {
        *cursor += 1;
    }
    while *cursor + 1 < data.len() {
        if data[*cursor] == b'E'
            && data[*cursor + 1] == b'I'
            && *cursor > 0
            && is_space(data[*cursor - 1])
        {
            *cursor += 2;
            return;
        }
        *cursor += 1;
    }
}

/// Drops every object the document does not reach from its trailer.
///
/// The walk starts at the trailer and follows references through arrays,
/// dictionaries and stream dictionaries, so anything still in use survives: the
/// page tree, annotations, form fields, fonts and pictures alike.
fn remove_unreferenced(doc: &mut Document) -> usize {
    let mut live: BTreeSet<ObjectId> = BTreeSet::new();
    let mut pending: Vec<Object> = doc.trailer.iter().map(|(_, value)| value.clone()).collect();
    while let Some(object) = pending.pop() {
        match object {
            Object::Reference(id) => {
                if live.insert(id) {
                    if let Ok(target) = doc.get_object(id) {
                        pending.push(target.clone());
                    }
                }
            }
            Object::Array(items) => pending.extend(items),
            Object::Dictionary(dict) => pending.extend(dict.iter().map(|(_, value)| value.clone())),
            Object::Stream(stream) => {
                pending.extend(stream.dict.iter().map(|(_, value)| value.clone()));
            }
            _ => {}
        }
    }
    let all: Vec<ObjectId> = doc.objects.keys().copied().collect();
    let mut removed = 0;
    for id in all {
        if !live.contains(&id) {
            doc.objects.remove(&id);
            removed += 1;
        }
    }
    removed
}

/// The resource dictionary a page draws from, whether it is written into the page
/// tree or referred to by it.
fn page_resources<'a>(doc: &'a Document, page_id: ObjectId) -> Option<&'a Dictionary> {
    let (inline, ids) = doc.get_page_resources(page_id).ok()?;
    inline.or_else(|| {
        ids.first()
            .and_then(|id| doc.get_object(*id).ok())
            .and_then(|object| object.as_dict().ok())
    })
}

/// Resolves `key` in `dict` to a dictionary, whether it is inline or indirect.
fn resolve_dict<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Result<&'a Dictionary, ()> {
    let value = dict.get(key).map_err(|_| ())?;
    let (_, value) = doc.dereference(value).map_err(|_| ())?;
    value.as_dict().map_err(|_| ())
}

#[cfg(test)]
mod readout_tests {
    use super::*;

    fn image(action: ImageAction) -> ImageReport {
        ImageReport {
            object: "12 0 R".to_string(),
            width_before: 800,
            height_before: 600,
            width_after: 800,
            height_after: 600,
            dpi_before: 300.0,
            dpi_after: 300.0,
            bytes_before: 90_000,
            bytes_after: 40_000,
            action,
        }
    }

    #[test]
    fn describe_changes_reports_each_lever_once() {
        let report = CompressReport {
            original_bytes: 2_000,
            rewritten_bytes: 1_900,
            output_bytes: 1_000,
            saved_bytes: 1_000,
            pages: 6,
            levers: vec![
                LeverReport {
                    lever: "images".to_string(),
                    bytes_after: 1_200,
                    detail: "1 downsampled, 1 recompressed, 0 left alone".to_string(),
                },
                LeverReport {
                    lever: "object streams".to_string(),
                    bytes_after: 1_000,
                    detail: "written on".to_string(),
                },
            ],
            images: vec![image(ImageAction::Recompressed), image(ImageAction::Downsampled)],
            images_kept: 0,
        };

        let changes = describe_changes(&report);
        assert_eq!(
            changes,
            vec![
                "images: 1 downsampled, 1 recompressed, 0 left alone".to_string(),
                "object streams: written on".to_string(),
            ]
        );
    }

    #[test]
    fn summary_does_not_dress_up_a_token_saving() {
        assert_eq!(
            summarize(1_000, 999, 0, true),
            "barely smaller: 1000 bytes to 999 bytes (0%)"
        );
        assert_eq!(
            summarize(1_000, 990, 1, true),
            "barely smaller: 1000 bytes to 990 bytes (1%)"
        );
        assert_eq!(
            summarize(1_000, 420, 58, true),
            "smaller: 1000 bytes to 420 bytes (58% less)"
        );
        assert_eq!(
            summarize(1_000, 1_000, 0, false),
            "the file did not get smaller: 1000 bytes in, 1000 bytes out"
        );
    }

    #[test]
    fn describe_changes_says_so_when_nothing_ran() {
        let report = CompressReport {
            original_bytes: 10,
            rewritten_bytes: 10,
            output_bytes: 9,
            saved_bytes: 1,
            pages: 1,
            levers: Vec::new(),
            images: Vec::new(),
            images_kept: 0,
        };

        assert_eq!(describe_changes(&report), vec!["nothing was changed".to_string()]);
    }
}
