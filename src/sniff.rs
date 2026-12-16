//! Content sniffing: does a file's leading bytes match its extension?
//!
//! Catches files whose extension lies about their content, such as macOS
//! AppleDouble `._IMG_1.jpg` metadata. Unknown extensions always pass.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::error::{Error, Result};

/// Bytes needed by the longest signature (JXL container).
pub const HEAD_LEN: usize = 16;

const JXL_CONTAINER: &[u8] = b"\x00\x00\x00\x0cJXL \x0d\x0a\x87\x0a";
const QUICKTIME_ATOMS: [&[u8]; 7] = [
    b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Jpeg,
    Png,
    Gif,
    Webp,
    Tiff,
    Isobmff,
    Jxl,
    QuickTime,
}

fn format_for(ext: &str) -> Option<Format> {
    let format = match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jpe" => Format::Jpeg,
        "png" => Format::Png,
        "gif" => Format::Gif,
        "webp" => Format::Webp,
        "tif" | "tiff" | "dng" | "nef" | "nrw" | "arw" | "sr2" | "pef" | "cr2" => Format::Tiff,
        "heic" | "heif" | "avif" | "cr3" => Format::Isobmff,
        "jxl" => Format::Jxl,
        "mp4" | "m4v" | "mov" => Format::QuickTime,
        _ => return None,
    };
    Some(format)
}

/// Whether `head` (the file's first bytes) fits the signature for `ext`.
/// Unknown extensions return `true`; a head too short for the signature
/// returns `false`.
#[must_use]
pub fn matches(ext: &str, head: &[u8]) -> bool {
    let Some(format) = format_for(ext) else {
        return true;
    };
    let box_type = head.get(4..8);
    match format {
        Format::Jpeg => head.starts_with(&[0xFF, 0xD8, 0xFF]),
        Format::Png => head.starts_with(b"\x89PNG\r\n\x1a\n"),
        Format::Gif => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
        Format::Webp => head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP".as_slice()),
        Format::Tiff => [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"]
            .iter()
            .any(|sig| head.starts_with(*sig)),
        Format::Isobmff => box_type == Some(b"ftyp".as_slice()),
        Format::Jxl => head.starts_with(&[0xFF, 0x0A]) || head.starts_with(JXL_CONTAINER),
        Format::QuickTime => box_type.is_some_and(|t| QUICKTIME_ATOMS.contains(&t)),
    }
}

/// Read up to [`HEAD_LEN`] bytes from the start of `path`.
pub fn read_head(path: &Path) -> Result<Vec<u8>> {
    let io_err = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = File::open(path).map_err(io_err)?;
    let mut head = Vec::with_capacity(HEAD_LEN);
    file.take(HEAD_LEN as u64)
        .read_to_end(&mut head)
        .map_err(io_err)?;
    Ok(head)
}

/// Whether `path`'s content matches its extension. Skips the read for
/// unknown or missing extensions.
pub fn content_matches(path: &Path) -> Result<bool> {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return Ok(true);
    };
    if format_for(ext).is_none() {
        return Ok(true);
    }
    Ok(matches(ext, &read_head(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPLE_DOUBLE: &[u8] = b"\x00\x05\x16\x07\x00\x02\x00\x00Mac OS X        ";

    #[test]
    fn jpeg() {
        assert!(matches("jpg", b"\xFF\xD8\xFF\xE0\x00\x10JFIF"));
        assert!(matches("JPEG", b"\xFF\xD8\xFF\xE1"));
        assert!(matches("jpe", b"\xFF\xD8\xFF\xDB"));
        assert!(!matches("jpg", b"\xFF\xD8"));
    }

    #[test]
    fn apple_double_as_jpg_fails() {
        assert!(!matches("jpg", APPLE_DOUBLE));
    }

    #[test]
    fn png() {
        assert!(matches("png", b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR"));
        assert!(!matches("png", b"\xFF\xD8\xFF\xE0"));
    }

    #[test]
    fn empty_png_fails() {
        assert!(!matches("png", b""));
    }

    #[test]
    fn gif() {
        assert!(matches("gif", b"GIF87a\x01\x00"));
        assert!(matches("gif", b"GIF89a\x01\x00"));
        assert!(!matches("gif", b"GIF90a"));
    }

    #[test]
    fn webp() {
        assert!(matches("webp", b"RIFF\x24\x00\x00\x00WEBPVP8 "));
        assert!(!matches("webp", b"RIFF\x24\x00\x00\x00WAVEfmt "));
        assert!(!matches("webp", b"RIFF\x24\x00"));
    }

    #[test]
    fn tiff_and_tiff_based_raw() {
        assert!(matches("tif", b"II*\0\x08\x00\x00\x00"));
        assert!(matches("tiff", b"MM\0*\x00\x00\x00\x08"));
        assert!(matches("dng", b"II*\0\x08\x00\x00\x00"));
        assert!(matches("nef", b"MM\0*\x00\x00\x00\x08"));
        assert!(matches("cr2", b"II*\0\x10\x00\x00\x00CR"));
        assert!(!matches("dng", APPLE_DOUBLE));
    }

    #[test]
    fn bigtiff() {
        assert!(matches("tiff", b"II+\0\x08\x00\x00\x00"));
        assert!(matches("tiff", b"MM\0+\x00\x08\x00\x00"));
    }

    #[test]
    fn heic_heif_avif() {
        assert!(matches("heic", b"\x00\x00\x00\x18ftypheic"));
        assert!(matches("heif", b"\x00\x00\x00\x18ftypmif1"));
        assert!(matches("avif", b"\x00\x00\x00\x1cftypavif"));
        assert!(matches("cr3", b"\x00\x00\x00\x18ftypcrx "));
        assert!(!matches("heic", b"\x00\x00\x00\x18mdat"));
        assert!(!matches("heic", b"\x00\x00\x00"));
    }

    #[test]
    fn jxl() {
        assert!(matches("jxl", b"\xFF\x0A\xFA\x1F"));
        assert!(matches("jxl", JXL_CONTAINER));
        assert!(!matches("jxl", b"\x00\x00\x00\x0cJXL "));
    }

    #[test]
    fn mp4_m4v_mov() {
        assert!(matches("mp4", b"\x00\x00\x00\x20ftypisom"));
        assert!(matches("m4v", b"\x00\x00\x00\x20ftypM4V "));
        for atom in QUICKTIME_ATOMS {
            let mut head = b"\x00\x00\x00\x08".to_vec();
            head.extend_from_slice(atom);
            assert!(matches("mov", &head), "atom {atom:?}");
        }
        assert!(!matches("mov", b"\x00\x00\x00\x08junk"));
        assert!(!matches("mp4", APPLE_DOUBLE));
    }

    #[test]
    fn unknown_extension_passes() {
        assert!(matches("pdf", b""));
        assert!(matches("txt", APPLE_DOUBLE));
    }

    #[test]
    fn content_matches_reads_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("._IMG_1.jpg");
        std::fs::write(&bad, APPLE_DOUBLE).unwrap();
        assert!(!content_matches(&bad).unwrap());
        let good = dir.path().join("IMG_1.JPG");
        std::fs::write(&good, b"\xFF\xD8\xFF\xE0rest").unwrap();
        assert!(content_matches(&good).unwrap());
        let other = dir.path().join("notes");
        std::fs::write(&other, b"").unwrap();
        assert!(content_matches(&other).unwrap());
    }
}
