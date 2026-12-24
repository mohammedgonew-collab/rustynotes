//! Reading the converter package.
//!
//! The archive is a plain ZIP made by the pack build, so all that is needed here is the
//! central directory, the two compression methods a ZIP made with `zip -9` or Windows'
//! own tool uses (stored and deflate), and a hard refusal of any entry whose name could
//! leave the destination folder.
//!
//! No new dependency: `flate2` is already in the tree through `png`, so deflate costs
//! nothing to link.

use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

/// What can go wrong while unpacking.
#[derive(Debug, thiserror::Error)]
pub enum ZipError {
    #[error("the archive could not be read: {0}")]
    Io(#[from] std::io::Error),
    #[error("the archive is not a ZIP file")]
    NotZip,
    #[error("the archive uses ZIP64, which this reader does not handle")]
    Zip64,
    #[error("the archive uses compression method {0}, which this reader does not handle")]
    Method(u16),
    #[error("the archive holds an entry that would be written outside the folder: {0}")]
    UnsafePath(String),
    #[error("the archive holds no files")]
    Empty,
}

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;

/// One entry from the central directory.
struct Entry {
    name: String,
    method: u16,
    compressed_size: u64,
    uncompressed_size: u64,
    local_offset: u64,
}

/// Unpacks `archive` into `dest`, returning how many files were written.
pub fn extract(archive: &Path, dest: &Path) -> Result<usize, ZipError> {
    let mut file = File::open(archive)?;
    let entries = central_directory(&mut file)?;
    fs::create_dir_all(dest)?;

    let mut written = 0usize;
    for entry in entries {
        let target = safe_join(dest, &entry.name)?;
        if entry.name.ends_with('/') {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }

        let start = local_data_start(&mut file, &entry)?;
        file.seek(SeekFrom::Start(start))?;
        let mut reader = BufReader::new(std::io::Read::by_ref(&mut file).take(entry.compressed_size));

        match entry.method {
            0 => {
                let mut out = File::create(&target)?;
                let copied = std::io::copy(&mut reader, &mut out)?;
                if copied != entry.uncompressed_size && entry.uncompressed_size != 0 {
                    return Err(ZipError::Io(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        format!("{} was shorter than the archive says", entry.name),
                    )));
                }
            }
            8 => {
                let mut decoder = flate2::read::DeflateDecoder::new(reader);
                let mut out = File::create(&target)?;
                std::io::copy(&mut decoder, &mut out)?;
            }
            other => return Err(ZipError::Method(other)),
        }
        written += 1;
    }

    if written == 0 {
        return Err(ZipError::Empty);
    }
    Ok(written)
}

/// Reads the central directory, which is where every entry's real size and offset is.
fn central_directory(file: &mut File) -> Result<Vec<Entry>, ZipError> {
    let length = file.metadata()?.len();
    let tail = length.min(66_000);
    file.seek(SeekFrom::Start(length - tail))?;
    let mut buffer = vec![0u8; tail as usize];
    file.read_exact(&mut buffer)?;

    let mut found = None;
    for index in (0..buffer.len().saturating_sub(21)).rev() {
        if u32::from_le_bytes([
            buffer[index],
            buffer[index + 1],
            buffer[index + 2],
            buffer[index + 3],
        ]) == EOCD_SIGNATURE
        {
            found = Some(index);
            break;
        }
    }
    let at = found.ok_or(ZipError::NotZip)?;
    let count = read_u16(&buffer, at + 10)? as usize;
    let directory_offset = read_u32(&buffer, at + 16)? as u64;
    if count == 0xffff || directory_offset == 0xffff_ffff {
        return Err(ZipError::Zip64);
    }

    file.seek(SeekFrom::Start(directory_offset))?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let mut header = [0u8; 46];
        file.read_exact(&mut header)?;
        if u32::from_le_bytes([header[0], header[1], header[2], header[3]]) != CENTRAL_SIGNATURE {
            return Err(ZipError::NotZip);
        }
        let method = u16::from_le_bytes([header[10], header[11]]);
        let compressed_size = u32::from_le_bytes([header[20], header[21], header[22], header[23]]) as u64;
        let uncompressed_size =
            u32::from_le_bytes([header[24], header[25], header[26], header[27]]) as u64;
        let name_length = u16::from_le_bytes([header[28], header[29]]) as usize;
        let extra_length = u16::from_le_bytes([header[30], header[31]]) as usize;
        let comment_length = u16::from_le_bytes([header[32], header[33]]) as usize;
        let local_offset = u32::from_le_bytes([header[42], header[43], header[44], header[45]]) as u64;

        let mut name = vec![0u8; name_length];
        file.read_exact(&mut name)?;
        if extra_length > 0 {
            let mut extra = vec![0u8; extra_length];
            file.read_exact(&mut extra)?;
        }
        if comment_length > 0 {
            let mut comment = vec![0u8; comment_length];
            file.read_exact(&mut comment)?;
        }

        entries.push(Entry {
            name: String::from_utf8_lossy(&name).replace('\\', "/"),
            method,
            compressed_size,
            uncompressed_size,
            local_offset,
        });
    }
    Ok(entries)
}

/// Where an entry's bytes begin: past the local header, whose name and extra fields can
/// differ in length from the central directory's copy.
fn local_data_start(file: &mut File, entry: &Entry) -> Result<u64, ZipError> {
    file.seek(SeekFrom::Start(entry.local_offset))?;
    let mut header = [0u8; 30];
    file.read_exact(&mut header)?;
    if u32::from_le_bytes([header[0], header[1], header[2], header[3]]) != LOCAL_SIGNATURE {
        return Err(ZipError::NotZip);
    }
    let name_length = u16::from_le_bytes([header[26], header[27]]) as u64;
    let extra_length = u16::from_le_bytes([header[28], header[29]]) as u64;
    Ok(entry.local_offset + 30 + name_length + extra_length)
}

/// Joins an entry name onto the destination, refusing anything that could escape it.
fn safe_join(dest: &Path, name: &str) -> Result<PathBuf, ZipError> {
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(dest.to_path_buf());
    }
    if name.starts_with('/') || name.contains(':') {
        return Err(ZipError::UnsafePath(name.to_owned()));
    }
    let mut path = dest.to_path_buf();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(ZipError::UnsafePath(name.to_owned()));
        }
        let candidate = Path::new(part);
        if candidate
            .components()
            .any(|piece| !matches!(piece, Component::Normal(_)))
        {
            return Err(ZipError::UnsafePath(name.to_owned()));
        }
        path.push(part);
    }
    Ok(path)
}

fn read_u16(buffer: &[u8], at: usize) -> Result<u16, ZipError> {
    let slice = buffer.get(at..at + 2).ok_or(ZipError::NotZip)?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(buffer: &[u8], at: usize) -> Result<u32, ZipError> {
    let slice = buffer.get(at..at + 4).ok_or(ZipError::NotZip)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Writes a small stored-method ZIP, used by the tests to build a real archive.
#[cfg(test)]
pub fn write_test_archive(path: &Path, files: &[(&str, &[u8])]) -> Result<(), ZipError> {
    use std::io::Write as _;

    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, body) in files {
        let offset = out.len() as u32;
        let mut local = Vec::new();
        local.extend_from_slice(&LOCAL_SIGNATURE.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&(body.len() as u32).to_le_bytes());
        local.extend_from_slice(&(body.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&local);
        /* The entry's bytes come straight after its local header. Leaving this out is
           what made the stored-entry test read a ZIP header back instead of the file:
           the reader was right and the fixture was writing an archive with no data in
           it. */
        out.extend_from_slice(body);

        directory.extend_from_slice(&CENTRAL_SIGNATURE.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u32.to_le_bytes());
        directory.extend_from_slice(&(body.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(body.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u32.to_le_bytes());
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let directory_offset = out.len() as u32;
    out.extend_from_slice(&directory);

    let mut end = Vec::new();
    end.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&(files.len() as u16).to_le_bytes());
    end.extend_from_slice(&(files.len() as u16).to_le_bytes());
    end.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    end.extend_from_slice(&directory_offset.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&end);

    let mut file = File::create(path)?;
    file.write_all(&out)?;
    Ok(())
}

/// Writes a ZIP whose entries are deflated, which is what the pack build produces and
/// the branch a real download takes.
#[cfg(test)]
pub fn write_deflated_test_archive(
    path: &Path,
    files: &[(&str, &[u8])],
 ) -> Result<(), ZipError> {
    use std::io::Write as _;

    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, body) in files {
        let offset = out.len() as u32;
        let mut encoder = flate2::write::DeflateEncoder::new(
            Vec::new(),
            flate2::Compression::best(),
        );
        encoder.write_all(body)?;
        let packed = encoder.finish()?;

        let mut local = Vec::new();
        local.extend_from_slice(&LOCAL_SIGNATURE.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&8u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        local.extend_from_slice(&(body.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&local);
        out.extend_from_slice(&packed);

        directory.extend_from_slice(&CENTRAL_SIGNATURE.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&8u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u32.to_le_bytes());
        directory.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(body.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u32.to_le_bytes());
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let directory_offset = out.len() as u32;
    out.extend_from_slice(&directory);

    let mut end = Vec::new();
    end.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&(files.len() as u16).to_le_bytes());
    end.extend_from_slice(&(files.len() as u16).to_le_bytes());
    end.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    end.extend_from_slice(&directory_offset.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&end);

    let mut file = File::create(path)?;
    file.write_all(&out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "rustynotes_zip_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&path).expect("scratch");
        path
    }

    #[test]
    fn a_deflated_archive_unpacks_to_the_original_bytes() {
        let dir = scratch("deflated");
        let archive = dir.join("pack.zip");
        let body = b"soffice program bytes, repeated enough to be worth deflating: ".repeat(40);
        write_deflated_test_archive(
            &archive,
            &[
                ("program/soffice.exe", body.as_slice()),
                ("share/registry/main.xcd", b"<registry/>"),
            ],
        )
        .expect("archive");
        let dest = dir.join("out");
        let count = extract(&archive, &dest).expect("extract");
        assert_eq!(count, 2);
        assert_eq!(
            fs::read(dest.join("program").join("soffice.exe")).expect("file"),
            body,
            "a deflated entry must come back as the bytes that went in"
        );
        assert_eq!(
            fs::read(dest.join("share").join("registry").join("main.xcd")).expect("file"),
            b"<registry/>"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stored_archive_unpacks_with_its_folders() {
        let dir = scratch("stored");
        let archive = dir.join("pack.zip");
        write_test_archive(
            &archive,
            &[
                ("program/soffice.exe", b"binary"),
                ("share/registry/main.xcd", b"<registry/>"),
            ],
        )
        .expect("archive");
        let dest = dir.join("out");
        let count = extract(&archive, &dest).expect("extract");
        assert_eq!(count, 2);
        assert_eq!(
            fs::read(dest.join("program").join("soffice.exe")).expect("file"),
            b"binary"
        );
        assert!(dest.join("share").join("registry").join("main.xcd").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_entry_that_climbs_out_of_the_folder_is_refused() {
        let dir = scratch("slip");
        let archive = dir.join("pack.zip");
        write_test_archive(&archive, &[("../escaped.txt", b"nope")]).expect("archive");
        let dest = dir.join("out");
        match extract(&archive, &dest) {
            Err(ZipError::UnsafePath(name)) => assert_eq!(name, "../escaped.txt"),
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert!(!dir.join("escaped.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_not_a_zip_is_reported_as_such() {
        let dir = scratch("notzip");
        let archive = dir.join("pack.zip");
        fs::write(&archive, b"this is not a zip file at all").expect("write");
        match extract(&archive, &dir.join("out")) {
            Err(ZipError::NotZip) => {}
            other => panic!("expected NotZip, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
