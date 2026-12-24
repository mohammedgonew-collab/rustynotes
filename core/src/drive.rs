//! Reading a Drive folder from the cloud, and keeping a copy only when asked.
//!
//! The folder he links is shared by link, so no Google sign-in is involved: the
//! folder id plus the project's API key are enough to list the folder and to
//! fetch one file's bytes. Nothing in this module writes to Drive: every call
//! is a `files.list` or a `files.get` with `alt=media`.
//!
//! Three rules are decided here, away from the network and the UI, so they can
//! be tested on their own:
//!
//! * Only a PDF is ever a handout. A listing row that is not a PDF is kept and
//!   shown, and nothing else in the app will open or fetch it.
//! * Bytes decide, not the name or the content-type header: a download is only
//!   accepted when its own first bytes say `%PDF-`.
//! * A folder can never fill the disk on its own. A single file, the number of
//!   files in one bulk run and the total already kept are all capped, and the
//!   plan says what it left out and why.

use std::collections::HashSet;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::scan::is_pdf;

/// How many rows one folder listing will keep.
///
/// A class folder holds handouts, not a library; past this the listing stops
/// and reports itself as truncated rather than growing without bound.
pub const MAX_LISTED_FILES: usize = 500;

/// The largest single file that will be fetched: 64 MiB.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The most this app will keep downloaded for one folder: 512 MiB.
pub const MAX_FOLDER_BYTES: u64 = 512 * 1024 * 1024;

/// The most files one "download all" run will fetch.
pub const MAX_BULK_FILES: usize = 50;

/// The most the PDF header may be offset into a file, per the PDF spec.
pub const PDF_HEADER_WINDOW: usize = 1024;

/// Why a Drive call or a listing could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveError {
    /// The link or the folder id is not one this app can read.
    BadLink(String),
    /// No key is saved in Settings, set in the environment, or carried by the build.
    NoKey,
    /// The network call itself failed.
    Network(String),
    /// Drive answered with an error object.
    Api { code: i64, message: String },
    /// Drive answered with something that is not the JSON this app expects.
    Malformed(String),
    /// The file is bigger than the app will fetch.
    TooBig { bytes: u64, limit: u64 },
    /// The bytes that came back are not a PDF, whatever the listing said.
    NotAPdf,
    /// The bytes could not be written to the cache.
    Io(String),
}

impl fmt::Display for DriveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadLink(reason) => write!(formatter, "that is not a Drive folder link: {reason}"),
            Self::NoKey => write!(
                formatter,
                "no Google API key is set: paste one in Settings, under Advanced"
            ),
            Self::Network(reason) => write!(formatter, "Drive could not be reached: {reason}"),
            Self::Api { code, message } => {
                write!(formatter, "Drive answered {code}: {message}")
            }
            Self::Malformed(reason) => write!(formatter, "Drive answered something unexpected: {reason}"),
            Self::TooBig { bytes, limit } => write!(
                formatter,
                "the file is {bytes} bytes and the limit is {limit}"
            ),
            Self::NotAPdf => write!(formatter, "the download is not a PDF"),
            Self::Io(reason) => write!(formatter, "the download could not be saved: {reason}"),
        }
    }
}

impl std::error::Error for DriveError {}

/// One row of a folder listing, as much of it as the library needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudFile {
    /// Drive's file id: stable, and the key a download is asked for by.
    pub id: String,
    /// The name shown in the library.
    pub name: String,
    /// Drive's own content type, when it sent one. Never trusted on its own.
    pub mime_type: Option<String>,
    /// Size in bytes, when Drive reported one.
    pub size: Option<u64>,
    /// Drive's `modifiedTime`, as it sent it.
    pub modified: Option<String>,
    /// Whether this row can ever be a handout: a PDF by name.
    pub is_pdf: bool,
}

/// One folder listing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<CloudFile>,
    /// Whether the listing stopped at [`MAX_LISTED_FILES`].
    pub truncated: bool,
}

/// The folder id in a link he pasted.
///
/// Accepts the three shapes a shared folder link comes in
/// (`drive.google.com/drive/folders/<id>`, the `u/0` variant, and a bare id),
/// and refuses anything else so a wrong paste is reported instead of being
/// stored and retried on every launch.
///
/// # Errors
///
/// Returns [`DriveError::BadLink`] when no folder id can be found.
pub fn folder_id_from_link(input: &str) -> Result<String, DriveError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(DriveError::BadLink("it is empty".into()));
    }
    // A link has to be a Drive link: any host with `/folders/` in the path is
    // not one, and a folder id copied out of one is the only other shape.
    let looks_like_url = text.contains("://") || text.starts_with("www.");
    if looks_like_url {
        let host_ok = text.contains("drive.google.com/") || text.contains("docs.google.com/drive/");
        if !host_ok {
            return Err(DriveError::BadLink("that link is not on Drive".into()));
        }
    }
    let mut candidate: Option<String> = None;
    for marker in ["/folders/", "/drive/folders/"] {
        if let Some(rest) = text.split(marker).nth(1) {
            let id = rest
                .split(['?', '#', '/', '&'])
                .next()
                .unwrap_or_default()
                .trim();
            if !id.is_empty() {
                candidate = Some(id.to_owned());
                break;
            }
        }
    }
    let id = match candidate {
        Some(id) => id,
        None => {
            // A bare id, which is what the address bar shows after the link is
            // opened once.
            let bare = text
                .split(['?', '#', '/', '&'])
                .next()
                .unwrap_or_default()
                .trim();
            if bare.len() >= 10 && bare.chars().all(is_id_char) {
                bare.to_owned()
            } else {
                return Err(DriveError::BadLink(
                    "paste the folder's link from Drive".into(),
                ));
            }
        }
    };
    if id.len() < 10 || !id.chars().all(is_id_char) {
        return Err(DriveError::BadLink("the folder id is not shaped like one".into()));
    }
    Ok(id)
}

/// The characters a Drive id is made of.
fn is_id_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
}

/// Whether these bytes open like a PDF.
///
/// The header may sit a little way in: the PDF spec allows leading junk before
/// `%PDF-`, but only within the first [`PDF_HEADER_WINDOW`] bytes. A file whose
/// header is further in is not treated as a PDF, and neither is a truncated one.
#[must_use]
pub fn header_is_pdf(bytes: &[u8]) -> bool {
    if bytes.len() < 5 {
        return false;
    }
    let window = bytes.len().min(PDF_HEADER_WINDOW);
    bytes[..window]
        .windows(5)
        .any(|slice| slice == b"%PDF-")
}

/// The `files.list` URL for one folder.
#[must_use]
pub fn list_url(folder_id: &str, key: &str, page_token: Option<&str>) -> String {
    let mut url = format!(
        "https://www.googleapis.com/drive/v3/files?q={}&key={}&fields=nextPageToken,files(id,name,mimeType,size,modifiedTime)&pageSize=100&supportsAllDrives=true&includeItemsFromAllDrives=true",
        percent_encode(&format!("'{folder_id}' in parents and trashed = false")),
        percent_encode(key)
    );
    if let Some(token) = page_token {
        url.push_str("&pageToken=");
        url.push_str(&percent_encode(token));
    }
    url
}

/// The `files.get?alt=media` URL for one file.
#[must_use]
pub fn media_url(file_id: &str, key: &str) -> String {
    format!(
        "https://www.googleapis.com/drive/v3/files/{}?alt=media&key={}&supportsAllDrives=true",
        percent_encode(file_id),
        percent_encode(key)
    )
}

/// Percent-encode everything that is not unreserved, so an id, a query or a key
/// cannot change the shape of the URL it lands in.
#[must_use]
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Reads one listing answer into rows.
///
/// A Drive error object is turned into [`DriveError::Api`] so the interface can
/// show Drive's own sentence (a folder that is not shared, a key that is not
/// allowed) instead of a parse failure.
///
/// # Errors
///
/// Returns [`DriveError::Malformed`] when the body is not the JSON this expects,
/// and [`DriveError::Api`] when Drive answered with an error.
pub fn parse_listing(body: &str) -> Result<Listing, DriveError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|err| DriveError::Malformed(err.to_string()))?;
    if let Some(error) = value.get("error") {
        let code = error.get("code").and_then(serde_json::Value::as_i64).unwrap_or(0);
        let message = error
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("no message")
            .to_owned();
        return Err(DriveError::Api { code, message });
    }
    let files = value
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| DriveError::Malformed("no files array".into()))?;
    let mut rows = Vec::with_capacity(files.len());
    for entry in files {
        let Some(id) = entry.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let name = entry
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let mime_type = entry
            .get("mimeType")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        // Drive sends `size` as a string; a Google Doc has none at all.
        let size = entry
            .get("size")
            .and_then(serde_json::Value::as_str)
            .and_then(|text| text.parse::<u64>().ok());
        let modified = entry
            .get("modifiedTime")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        rows.push(CloudFile {
            id: id.to_owned(),
            is_pdf: is_pdf(&name),
            name,
            mime_type,
            size,
            modified,
        });
    }
    let truncated = value
        .get("nextPageToken")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|token| !token.is_empty());
    Ok(Listing { files: rows, truncated })
}

/// The next page token in a listing answer, when there is one.
///
/// # Errors
///
/// Returns [`DriveError::Malformed`] when the body is not JSON.
pub fn next_page_token(body: &str) -> Result<Option<String>, DriveError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|err| DriveError::Malformed(err.to_string()))?;
    Ok(value
        .get("nextPageToken")
        .and_then(serde_json::Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned))
}

/// What one bulk run will fetch, and what it leaves behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadPlan {
    /// The files to fetch, in listing order.
    pub fetch: Vec<CloudFile>,
    /// Rows passed over because they are not a PDF.
    pub not_pdf: usize,
    /// PDFs already kept on disk.
    pub already: usize,
    /// PDFs left out because the run's file cap was reached.
    pub over_count: usize,
    /// PDFs left out because the folder's byte cap would be passed.
    pub over_size: usize,
}

impl DownloadPlan {
    /// Whether there is anything to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fetch.is_empty()
    }
}

/// Decides what a bulk download may fetch.
///
/// `already` is the set of file ids already on disk, and `kept_bytes` the total
/// this folder is already using. The caps are checked in listing order so a
/// partial run is repeatable: the same folder and the same cache always leave
/// the same files for next time.
#[must_use]
pub fn plan_download(files: &[CloudFile], already: &HashSet<String>, kept_bytes: u64) -> DownloadPlan {
    let mut plan = DownloadPlan::default();
    let mut bytes = kept_bytes;
    for file in files {
        if !file.is_pdf {
            plan.not_pdf += 1;
            continue;
        }
        if already.contains(&file.id) {
            plan.already += 1;
            continue;
        }
        if plan.fetch.len() >= MAX_BULK_FILES {
            plan.over_count += 1;
            continue;
        }
        let size = file.size.unwrap_or(0);
        if size > MAX_FILE_BYTES {
            plan.over_size += 1;
            continue;
        }
        if bytes.saturating_add(size) > MAX_FOLDER_BYTES {
            plan.over_size += 1;
            continue;
        }
        bytes = bytes.saturating_add(size);
        plan.fetch.push(file.clone());
    }
    plan
}

/// The name a downloaded file is kept under inside the cache.
///
/// The Drive id alone: ids are URL-safe and unique, so a file whose name
/// carries a slash, a colon or a Windows device name cannot escape the cache
/// folder or collide with another handout.
#[must_use]
pub fn cache_file_name(file_id: &str) -> String {
    let safe: String = file_id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .collect();
    format!("{safe}.pdf")
}

/// The cache folder for one Drive folder.
#[must_use]
pub fn cache_dir(app_data: &Path, folder_id: &str) -> PathBuf {
    let safe: String = folder_id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .collect();
    app_data.join("drive").join(safe)
}

/// Bytes already kept for one folder, from the paths the library recorded.
#[must_use]
pub fn kept_bytes(paths: impl IntoIterator<Item = Option<PathBuf>>) -> u64 {
    paths
        .into_iter()
        .flatten()
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|meta| meta.len())
        .sum()
}

/// Something that can fetch a URL and give back the body.
///
/// The tests use a fake, so no test ever reaches the network; the app uses
/// [`UreqFetch`].
pub trait Fetch {
    /// Fetches `url`, refusing a body larger than `limit` bytes.
    ///
    /// # Errors
    ///
    /// Returns [`DriveError::Network`] when the request fails and
    /// [`DriveError::TooBig`] when the body passes `limit`.
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, DriveError>;
}

/// Lists a folder, following Drive's own paging.
///
/// # Errors
///
/// Any [`DriveError`] from the network, from Drive, or from the answer itself.
pub fn list_folder(
    fetch: &dyn Fetch,
    folder_id: &str,
    key: &str,
) -> Result<Listing, DriveError> {
    if key.trim().is_empty() {
        return Err(DriveError::NoKey);
    }
    let mut listing = Listing::default();
    let mut token: Option<String> = None;
    loop {
        let url = list_url(folder_id, key, token.as_deref());
        let body = fetch.get(&url, 4 * 1024 * 1024)?;
        let text = String::from_utf8(body)
            .map_err(|err| DriveError::Malformed(err.to_string()))?;
        let page = parse_listing(&text)?;
        listing.files.extend(page.files);
        if listing.files.len() >= MAX_LISTED_FILES {
            listing.files.truncate(MAX_LISTED_FILES);
            listing.truncated = true;
            break;
        }
        match next_page_token(&text)? {
            Some(next) => token = Some(next),
            None => break,
        }
    }
    Ok(listing)
}

/// Fetches one file's bytes and refuses anything that is not a PDF.
///
/// The check is on the bytes, after the download: the listing's name and Drive's
/// content type are both claims, and a shared folder is not a trusted place.
///
/// # Errors
///
/// [`DriveError::TooBig`] when the body passes [`MAX_FILE_BYTES`],
/// [`DriveError::NotAPdf`] when the bytes do not open like a PDF.
pub fn fetch_pdf(fetch: &dyn Fetch, file_id: &str, key: &str) -> Result<Vec<u8>, DriveError> {
    if key.trim().is_empty() {
        return Err(DriveError::NoKey);
    }
    let bytes = fetch.get(&media_url(file_id, key), MAX_FILE_BYTES)?;
    if !header_is_pdf(&bytes) {
        return Err(DriveError::NotAPdf);
    }
    Ok(bytes)
}

/// Writes a verified download into the cache folder.
///
/// The bytes are checked again here, so a caller that skipped [`fetch_pdf`]
/// still cannot put a non-PDF on disk under a `.pdf` name.
///
/// # Errors
///
/// [`DriveError::NotAPdf`] when the bytes are not a PDF, [`DriveError::TooBig`]
/// when they pass [`MAX_FILE_BYTES`], and [`DriveError::Io`] when the write fails.
pub fn save_download(dir: &Path, file_id: &str, bytes: &[u8]) -> Result<PathBuf, DriveError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(DriveError::TooBig {
            bytes: bytes.len() as u64,
            limit: MAX_FILE_BYTES,
        });
    }
    if !header_is_pdf(bytes) {
        return Err(DriveError::NotAPdf);
    }
    std::fs::create_dir_all(dir).map_err(|err| DriveError::Io(err.to_string()))?;
    let path = dir.join(cache_file_name(file_id));
    // Write beside the target and rename, so a half-written download never sits
    // under the name the library would open.
    let staging = dir.join(format!("{}.part", cache_file_name(file_id)));
    std::fs::write(&staging, bytes).map_err(|err| DriveError::Io(err.to_string()))?;
    std::fs::rename(&staging, &path).map_err(|err| DriveError::Io(err.to_string()))?;
    Ok(path)
}

/// Seconds since the Unix epoch for an RFC 3339 timestamp, as Drive writes one.
///
/// Drive's `modifiedTime` looks like `2026-12-20T10:00:00.000Z`. The fraction is
/// dropped: a comparison here answers "did this change after the copy was taken",
/// and a second is close enough for that. A trailing offset is honoured, and a
/// timestamp without one is read as UTC, which is what Drive sends.
///
/// Returns `None` for anything this does not recognise, so an unexpected shape is
/// never read as an old file.
#[must_use]
pub fn parse_timestamp(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    if !matches!(bytes[10], b'T' | b't' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let hour: i64 = text.get(11..13)?.parse().ok()?;
    let minute: i64 = text.get(14..16)?.parse().ok()?;
    let second: i64 = text.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let mut rest = &text[19..];
    if let Some(stripped) = rest.strip_prefix('.') {
        let digits =
            stripped.len() - stripped.trim_start_matches(|ch: char| ch.is_ascii_digit()).len();
        if digits == 0 {
            return None;
        }
        rest = &stripped[digits..];
    }
    let offset_seconds = match rest {
        "" | "Z" | "z" => 0_i64,
        other => {
            let sign = match other.as_bytes().first()? {
                b'+' => 1_i64,
                b'-' => -1_i64,
                _ => return None,
            };
            let body = &other[1..];
            let (hours, minutes) = match body.len() {
                5 if body.as_bytes()[2] == b':' => (
                    body.get(0..2)?.parse::<i64>().ok()?,
                    body.get(3..5)?.parse::<i64>().ok()?,
                ),
                4 => (
                    body.get(0..2)?.parse::<i64>().ok()?,
                    body.get(2..4)?.parse::<i64>().ok()?,
                ),
                2 => (body.parse::<i64>().ok()?, 0),
                _ => return None,
            };
            sign * (hours * 3600 + minutes * 60)
        }
    };

    Some(
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
            - offset_seconds,
    )
}

/// Days from 1970-01-01 to a proleptic Gregorian date.
///
/// Howard Hinnant's `days_from_civil`, so a date is a number without a calendar
/// library and without a leap-year table of our own.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Whether a folder's version of a file is newer than the version a copy was taken at.
///
/// Both are Drive `modifiedTime` strings. Two timestamps that cannot be read are
/// compared as text, so a shape this does not know still counts as changed rather
/// than as current.
#[must_use]
pub fn version_is_newer(remote: &str, copy: &str) -> bool {
    match (parse_timestamp(remote), parse_timestamp(copy)) {
        (Some(remote), Some(copy)) => remote > copy,
        _ => remote.trim() != copy.trim(),
    }
}

/// Whether a version is newer than a moment recorded as Unix seconds.
///
/// Used for a copy taken before its own version was recorded: the copy was written
/// at `seconds`, so a remote version after that is newer than the copy.
#[must_use]
pub fn version_is_newer_than_seconds(remote: &str, seconds: i64) -> bool {
    parse_timestamp(remote).is_some_and(|remote| remote > seconds)
}

/// The SHA-256 of some bytes, lowercase hex.
///
/// Used where a log has to name exactly which bytes came back without shipping
/// the file anywhere: a smoke run prints it, and a later run can be compared.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The app's HTTP client.
pub struct UreqFetch;

impl Fetch for UreqFetch {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, DriveError> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(60))
            .build();
        let response = agent.get(url).call().map_err(|err| match err {
            ureq::Error::Status(code, response) => {
                let body = response.into_string().unwrap_or_default();
                match parse_listing(&body) {
                    Err(DriveError::Api { code: api_code, message }) => {
                        DriveError::Api { code: api_code, message }
                    }
                    _ => DriveError::Api { code: i64::from(code), message: body },
                }
            }
            ureq::Error::Transport(transport) => DriveError::Network(transport.to_string()),
        })?;
        let mut body = Vec::new();
        response
            .into_reader()
            .take(limit + 1)
            .read_to_end(&mut body)
            .map_err(|err| DriveError::Network(err.to_string()))?;
        if body.len() as u64 > limit {
            return Err(DriveError::TooBig {
                bytes: body.len() as u64,
                limit,
            });
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeFetch {
        answers: std::collections::HashMap<String, String>,
    }

    impl Fetch for FakeFetch {
        fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, DriveError> {
            let body = self
                .answers
                .get(url)
                .ok_or_else(|| DriveError::Network(format!("no answer for {url}")))?;
            if body.len() as u64 > limit {
                return Err(DriveError::TooBig {
                    bytes: body.len() as u64,
                    limit,
                });
            }
            Ok(body.clone().into_bytes())
        }
    }

    const KEY: &str = "test-key";

    fn file(id: &str, name: &str, size: Option<u64>) -> CloudFile {
        CloudFile {
            id: id.into(),
            name: name.into(),
            mime_type: Some("application/pdf".into()),
            size,
            modified: None,
            is_pdf: is_pdf(name),
        }
    }

    #[test]
    fn a_folder_link_is_read_in_the_shapes_drive_hands_out() {
        let id = "1AbCdEfGhIjKlMnOpQrStUvWxYz";
        for link in [
            format!("https://drive.google.com/drive/folders/{id}"),
            format!("https://drive.google.com/drive/u/0/folders/{id}?usp=sharing"),
            format!("  https://drive.google.com/drive/folders/{id}/  "),
            format!("{id}"),
        ] {
            assert_eq!(folder_id_from_link(&link).unwrap(), id, "{link}");
        }
    }

    #[test]
    fn something_that_is_not_a_folder_link_is_refused() {
        for link in [
            "",
            "   ",
            "https://example.com/folders/1AbCdEfGhIjKlMnOp",
            "https://drive.google.com/drive/folders/",
            "not an id at all",
            "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrSt/view",
        ] {
            assert!(folder_id_from_link(link).is_err(), "{link} was accepted");
        }
    }

    #[test]
    fn only_a_pdf_header_counts_and_it_may_sit_a_little_way_in() {
        assert!(header_is_pdf(b"%PDF-1.7\n..."));
        assert!(header_is_pdf(&[b'j', b'u', b'n', b'k', b'%', b'P', b'D', b'F', b'-']));
        assert!(!header_is_pdf(b"%PD-1.7"));
        assert!(!header_is_pdf(b""));
        assert!(!header_is_pdf(b"MZ\x90\x00\x03\x00\x00\x00"));
        // Past the window the spec allows, so it is not treated as a PDF.
        let mut late = vec![b'x'; PDF_HEADER_WINDOW];
        late.extend_from_slice(b"%PDF-1.7");
        assert!(!header_is_pdf(&late));
    }

    #[test]
    fn a_listing_is_read_with_its_sizes_and_its_non_pdfs() {
        let body = r#"{
            "files": [
                {"id":"a","name":"Local Cardiac Examination v1.pdf","mimeType":"application/pdf","size":"1200","modifiedTime":"2026-12-20T10:00:00Z"},
                {"id":"b","name":"slides.pptx","mimeType":"application/vnd.openxmlformats-officedocument.presentationml.presentation","size":"900"},
                {"id":"c","name":"no size.pdf"}
            ]
        }"#;
        let listing = parse_listing(body).unwrap();
        assert_eq!(listing.files.len(), 3);
        assert!(listing.files[0].is_pdf);
        assert_eq!(listing.files[0].size, Some(1200));
        assert_eq!(listing.files[0].modified.as_deref(), Some("2026-12-20T10:00:00Z"));
        assert!(!listing.files[1].is_pdf, "a pptx is listed but is not a handout");
        assert_eq!(listing.files[2].size, None);
        assert!(!listing.truncated);
    }

    #[test]
    fn a_listing_with_more_pages_says_so() {
        let body = r#"{"nextPageToken":"tok","files":[]}"#;
        let listing = parse_listing(body).unwrap();
        assert!(listing.truncated);
        assert_eq!(next_page_token(body).unwrap().as_deref(), Some("tok"));
        assert_eq!(next_page_token(r#"{"files":[]}"#).unwrap(), None);
    }

    #[test]
    fn drives_own_error_is_reported_in_its_own_words() {
        let body = r#"{"error":{"code":404,"message":"File not found: abc.","errors":[]}}"#;
        let err = parse_listing(body).unwrap_err();
        assert_eq!(
            err,
            DriveError::Api { code: 404, message: "File not found: abc.".into() }
        );
        assert!(err.to_string().contains("File not found"));
        assert!(matches!(
            parse_listing("<html>not json</html>"),
            Err(DriveError::Malformed(_))
        ));
    }

    #[test]
    fn the_urls_carry_the_query_and_the_key_escaped() {
        let url = list_url("folder-id", "key/with+odd", None);
        assert!(url.contains("q=%27folder-id%27%20in%20parents"));
        assert!(url.contains("key=key%2Fwith%2Bodd"));
        assert!(!url.contains("pageToken="));
        let paged = list_url("folder-id", KEY, Some("next token"));
        assert!(paged.contains("pageToken=next%20token"));
        let media = media_url("file-id", KEY);
        assert!(media.contains("/files/file-id?alt=media"));
        assert!(media.contains("supportsAllDrives=true"));
    }

    #[test]
    fn a_bulk_run_fetches_pdfs_only_and_stops_at_its_caps() {
        let files = vec![
            file("a", "one.pdf", Some(10)),
            file("b", "two.pptx", Some(10)),
            file("c", "three.pdf", Some(10)),
        ];
        let mut already = HashSet::new();
        already.insert("c".to_owned());
        let plan = plan_download(&files, &already, 0);
        assert_eq!(plan.fetch.len(), 1);
        assert_eq!(plan.fetch[0].id, "a");
        assert_eq!(plan.not_pdf, 1);
        assert_eq!(plan.already, 1);
        assert!(!plan.is_empty());
    }

    #[test]
    fn a_bulk_run_stops_at_the_file_cap() {
        let files: Vec<CloudFile> = (0..MAX_BULK_FILES + 3)
            .map(|index| file(&format!("f{index}"), "handout.pdf", Some(1)))
            .collect();
        let plan = plan_download(&files, &HashSet::new(), 0);
        assert_eq!(plan.fetch.len(), MAX_BULK_FILES);
        assert_eq!(plan.over_count, 3);
    }

    #[test]
    fn a_bulk_run_stops_at_the_byte_cap() {
        // Eight files of the per-file cap fill the folder's own cap exactly; the
        // ninth would pass it.
        let files: Vec<CloudFile> = (0..9)
            .map(|index| file(&format!("f{index}"), "handout.pdf", Some(MAX_FILE_BYTES)))
            .collect();
        let plan = plan_download(&files, &HashSet::new(), 0);
        assert_eq!(plan.fetch.len(), 8);
        assert_eq!(plan.over_size, 1, "the ninth would pass the folder cap");
    }

    #[test]
    fn one_file_over_the_size_cap_is_left_out() {
        let files = vec![
            file("a", "huge.pdf", Some(MAX_FILE_BYTES + 1)),
            file("b", "fine.pdf", Some(1024)),
        ];
        let plan = plan_download(&files, &HashSet::new(), 0);
        assert_eq!(plan.fetch.len(), 1);
        assert_eq!(plan.fetch[0].id, "b");
        assert_eq!(plan.over_size, 1);
    }

    #[test]
    fn a_download_is_kept_under_its_id_so_a_name_cannot_escape_the_cache() {
        assert_eq!(cache_file_name("1AbC-_9"), "1AbC-_9.pdf");
        assert_eq!(cache_file_name("../../evil"), "evil.pdf");
        assert_eq!(cache_file_name("CON"), "CON.pdf");
        let dir = cache_dir(Path::new("C:/data"), "folder/id");
        assert_eq!(dir, Path::new("C:/data").join("drive").join("folderid"));
    }

    #[test]
    fn a_drive_timestamp_is_read_as_seconds_and_offsets_are_honoured() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_timestamp("2026-12-20T10:00:00Z"), Some(1_797_760_800));
        // The same instant written with an offset and with a fraction.
        assert_eq!(parse_timestamp("2026-12-20T12:00:00+02:00"), Some(1_797_760_800));
        assert_eq!(parse_timestamp("2026-12-20T10:00:00.000Z"), Some(1_797_760_800));
        assert_eq!(parse_timestamp("2024-02-29T23:59:59Z"), Some(1_709_251_199));
        // A timestamp with no zone is UTC, which is what Drive sends.
        assert_eq!(parse_timestamp("2026-12-20T10:00:00"), Some(1_797_760_800));
    }

    #[test]
    fn a_timestamp_that_is_not_one_is_not_read_as_an_old_file() {
        for bad in [
            "",
            "yesterday",
            "2026-12-20",
            "2026-13-20T10:00:00Z",
            "2026-12-20T25:00:00Z",
            "2026-12-20T10:00:00.Z",
            "2026-12-20T10:00:00+",
            "2026/12/20 10:00:00Z",
        ] {
            assert_eq!(parse_timestamp(bad), None, "{bad} was read as a timestamp");
        }
    }

    #[test]
    fn a_copy_is_stale_only_when_the_folder_has_something_newer() {
        let copy = "2026-12-20T10:00:00.000Z";
        assert!(version_is_newer("2026-12-21T10:00:00.000Z", copy), "a later version wins");
        assert!(!version_is_newer(copy, copy), "the same version is current");
        assert!(
            !version_is_newer("2026-12-19T10:00:00.000Z", copy),
            "an older folder version never makes the copy stale"
        );
        // Different spellings of one instant are the same version, not a change.
        assert!(!version_is_newer("2026-12-20T10:00:00Z", copy));
        // A shape the parser does not know still counts as changed.
        assert!(version_is_newer("whenever", copy));
        assert!(!version_is_newer("whenever", "whenever"));
    }

    #[test]
    fn a_copy_is_compared_with_the_moment_it_was_written_when_its_version_is_unknown() {
        // 2026-12-20T10:00:00Z is 1_797_760_800.
        assert!(version_is_newer_than_seconds("2026-12-20T10:00:01Z", 1_797_760_800));
        assert!(!version_is_newer_than_seconds("2026-12-20T10:00:00Z", 1_797_760_800));
        assert!(!version_is_newer_than_seconds("2026-12-19T10:00:00Z", 1_797_760_800));
        assert!(!version_is_newer_than_seconds("not a time", 1_797_760_800));
    }

    #[test]
    fn the_checksum_of_a_download_is_the_sha256_of_its_bytes() {
        // The SHA-256 of "abc", so the helper is pinned to the real function and
        // not to whatever formatting it happens to produce.
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(sha256_hex(b"").len(), 64);
    }

    #[test]
    fn a_fetched_file_must_open_like_a_pdf() {
        let mut answers = std::collections::HashMap::new();
        answers.insert(media_url("good", KEY), "%PDF-1.7 handout".to_owned());
        answers.insert(media_url("bad", KEY), "PK\x03\x04 a zip".to_owned());
        let fetch = FakeFetch { answers };
        assert_eq!(
            fetch_pdf(&fetch, "good", KEY).unwrap(),
            b"%PDF-1.7 handout".to_vec()
        );
        assert_eq!(fetch_pdf(&fetch, "bad", KEY).unwrap_err(), DriveError::NotAPdf);
    }

    #[test]
    fn saving_writes_a_pdf_and_refuses_anything_else() {
        let dir = std::env::temp_dir().join(format!("rn-drive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = save_download(&dir, "abc", b"%PDF-1.4 notes").unwrap();
        assert!(path.ends_with("abc.pdf"));
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 notes".to_vec());
        assert_eq!(
            save_download(&dir, "zip", b"PK\x03\x04").unwrap_err(),
            DriveError::NotAPdf
        );
        assert!(!dir.join("zip.pdf").exists(), "a refused file is not left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn listing_a_folder_needs_a_key_and_reads_every_page() {
        let mut answers = std::collections::HashMap::new();
        answers.insert(
            list_url("folder", KEY, None),
            r#"{"nextPageToken":"t2","files":[{"id":"a","name":"one.pdf"}]}"#.to_owned(),
        );
        answers.insert(
            list_url("folder", KEY, Some("t2")),
            r#"{"files":[{"id":"b","name":"two.pdf"}]}"#.to_owned(),
        );
        let fetch = FakeFetch { answers };
        let listing = list_folder(&fetch, "folder", KEY).unwrap();
        assert_eq!(listing.files.len(), 2);
        assert_eq!(listing.files[1].id, "b");
        assert!(!listing.truncated);
        assert_eq!(list_folder(&fetch, "folder", "  ").unwrap_err(), DriveError::NoKey);
    }
}
