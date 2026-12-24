//! The converter package: what the app offers to download, and where from.
//!
//! The installer does not carry LibreOffice: it is 98 MB compressed and about 270 MB
//! unpacked, which is several times the whole app. It is fetched once, on the first
//! deck, and after that the app works offline.
//!
//! The numbers below are filled in by the pack build (`scripts/pack-libreoffice.ps1`),
//! the same way the OCR pins are filled in by theirs. Until a build has produced the
//! archive, `sha256` is empty and [`Package::is_pinned`] is false: an unpinned package
//! is never offered, because a download that cannot be checked is worse than no
//! feature.

/// The package this build knows how to fetch.
#[derive(Debug, Clone, Copy)]
pub struct Package {
    /// LibreOffice version the tree was trimmed from.
    pub version: &'static str,
    /// Where the archive lives.
    pub url: &'static str,
    /// SHA-256 of the archive, lowercase hex. Empty until a pack build fills it in.
    pub sha256: &'static str,
    /// Size of the archive, for the one-time notice before anything is downloaded.
    pub compressed_bytes: u64,
    /// Size on disk once unpacked, for the same notice.
    pub unpacked_bytes: u64,
    /// Licence of the tree, shown with the download.
    pub licence: &'static str,
    /// Where the tree comes from, so the offer can say it.
    pub source_url: &'static str,
}

impl Package {
    /// True when this build carries a hash to check the download against.
    pub fn is_pinned(&self) -> bool {
        self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// The archive's file name, taken from the URL.
    pub fn file_name(&self) -> &'static str {
        self.url
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("libreoffice-impress.zip")
    }
}

/// The pinned package.
pub const PACKAGE: Package = Package {
    version: "26.8.4",
    url: "https://github.com/rustynotes/lo-pack/releases/download/26.8.4/libreoffice-impress-26.8.4-win64.zip",
    /* Filled in by the first pack build; see docs/powerpoint-route.md. */
    sha256: "",
    compressed_bytes: 0,
    unpacked_bytes: 0,
    licence: "MPL-2.0",
    source_url: "https://download.documentfoundation.org/libreoffice/stable/26.8.4/",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unfilled_pin_is_never_treated_as_pinned() {
        assert!(!PACKAGE.is_pinned(), "the placeholder must not pass the check");
        let filled = Package {
            sha256: "0f343b0931126a20f133d67c2b018a3c3b3f0d0a1c3f2a5c3b6c1a2b3c4d5e6f",
            ..PACKAGE
        };
        assert!(filled.is_pinned());
    }

    #[test]
    fn the_archive_name_comes_from_the_url() {
        assert_eq!(PACKAGE.file_name(), "libreoffice-impress-26.8.4-win64.zip");
    }
}
