//! Media type by extension and image analysis (orientation, EXIF capture
//! date). Images are never fully decoded: dimensions come from the file
//! header or from EXIF, so even large RAW files cost only a few KB of reads.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum MediaType {
    Image,
    Document,
    Video,
    Audio,
    App,
    Archive,
    Other,
}

impl MediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            MediaType::Image => "IMAGE",
            MediaType::Document => "DOCUMENT",
            MediaType::Video => "VIDEO",
            MediaType::Audio => "AUDIO",
            MediaType::App => "APP",
            MediaType::Archive => "ARCHIVE",
            MediaType::Other => "OTHER",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "IMAGE" => MediaType::Image,
            "DOCUMENT" => MediaType::Document,
            "VIDEO" => MediaType::Video,
            "AUDIO" => MediaType::Audio,
            "APP" => MediaType::App,
            "ARCHIVE" => MediaType::Archive,
            _ => MediaType::Other,
        }
    }
}

pub const IMAGE_EXT: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "heic", "heif", "gif", "bmp", "tif", "tiff", "arw", "cr2", "cr3", "nef", "dng", "orf", "rw2", "raf",
];
/// Raw/HEIF formats the `image` crate cannot read; dimensions come from EXIF.
const EXIF_ONLY_EXT: &[&str] = &["heic", "heif", "arw", "cr2", "cr3", "nef", "dng", "orf", "rw2", "raf"];
pub const DOCUMENT_EXT: &[&str] = &["pdf", "docx", "doc", "odt", "rtf", "txt", "md", "xlsx", "xls", "xlsm", "ods", "csv", "pptx", "ppt"];
pub const SPREADSHEET_EXT: &[&str] = &["xlsx", "xls", "xlsm", "ods", "csv"];
pub const VIDEO_EXT: &[&str] = &["mp4", "mov", "mkv", "avi", "webm", "m4v", "wmv", "mts", "m2ts", "3gp", "mpg", "mpeg"];
pub const AUDIO_EXT: &[&str] = &["mp3", "flac", "wav", "aac", "ogg", "m4a", "wma", "opus", "aiff"];
pub const APP_EXT: &[&str] = &["exe", "msi", "iso", "dmg", "apk", "appx", "msix", "pkg", "deb", "img"];
pub const ARCHIVE_EXT: &[&str] = &["zip", "rar", "7z", "tar", "gz", "bz2", "xz"];

pub fn media_type_for(extension: Option<&str>) -> MediaType {
    let Some(ext) = extension else { return MediaType::Other };
    let ext = ext.to_ascii_lowercase();
    let e = ext.as_str();
    if IMAGE_EXT.contains(&e) {
        MediaType::Image
    } else if DOCUMENT_EXT.contains(&e) {
        MediaType::Document
    } else if VIDEO_EXT.contains(&e) {
        MediaType::Video
    } else if AUDIO_EXT.contains(&e) {
        MediaType::Audio
    } else if APP_EXT.contains(&e) {
        MediaType::App
    } else if ARCHIVE_EXT.contains(&e) {
        MediaType::Archive
    } else {
        MediaType::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Orientation {
    Portrait,
    Landscape,
    Square,
}

impl Orientation {
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::Portrait => "PORTRAIT",
            Orientation::Landscape => "LANDSCAPE",
            Orientation::Square => "SQUARE",
        }
    }
    /// Folder name used by the blueprint (`{orientation}`).
    pub fn german(self) -> &'static str {
        match self {
            Orientation::Portrait => "Hochformat",
            Orientation::Landscape => "Querformat",
            Orientation::Square => "Quadratisch",
        }
    }
    pub fn from_dimensions(width: u32, height: u32) -> Self {
        match height.cmp(&width) {
            std::cmp::Ordering::Greater => Orientation::Portrait,
            std::cmp::Ordering::Less => Orientation::Landscape,
            std::cmp::Ordering::Equal => Orientation::Square,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageInfo {
    /// Displayed size, i.e. after applying the EXIF orientation tag.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: Option<Orientation>,
    /// `YYYY-MM-DD HH:MM:SS` from DateTimeOriginal (or DateTimeDigitized).
    pub exif_date: Option<String>,
}

struct Exif {
    rotated: bool,
    date: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

fn read_exif(path: &Path) -> Option<Exif> {
    let file = File::open(path).ok()?;
    let exif = exif::Reader::new().read_from_container(&mut BufReader::new(file)).ok()?;
    let uint = |tag: exif::Tag| -> Option<u32> {
        exif.fields()
            .filter(|f| f.tag == tag)
            .filter_map(|f| f.value.get_uint(0))
            .max()
    };
    // EXIF orientation 5–8 means the stored image is rotated by 90°.
    let rotated = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .is_some_and(|o| (5..=8).contains(&o));
    let date = [exif::Tag::DateTimeOriginal, exif::Tag::DateTimeDigitized, exif::Tag::DateTime]
        .iter()
        .find_map(|tag| {
            let f = exif.fields().find(|f| f.tag == *tag)?;
            match &f.value {
                exif::Value::Ascii(v) => v.first().and_then(|b| normalize_exif_date(&String::from_utf8_lossy(b))),
                _ => None,
            }
        });
    // PixelX/YDimension describe the main image; ImageWidth/Length in RAW
    // files often belong to a thumbnail, so they are only a fallback (max).
    let width = uint(exif::Tag::PixelXDimension).or_else(|| uint(exif::Tag::ImageWidth));
    let height = uint(exif::Tag::PixelYDimension).or_else(|| uint(exif::Tag::ImageLength));
    Some(Exif { rotated, date, width, height })
}

/// `2021:04:08 18:23:19` → `2021-04-08 18:23:19`. Rejects the all-zero
/// placeholder some cameras write.
pub fn normalize_exif_date(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_end_matches('\0');
    if raw.len() < 19 {
        return None;
    }
    let b = raw.as_bytes();
    let digits = |r: std::ops::Range<usize>| raw.get(r.clone()).filter(|s| s.bytes().all(|c| c.is_ascii_digit())).map(|s| s.to_string());
    let (y, mo, d, h, mi, s) = (digits(0..4)?, digits(5..7)?, digits(8..10)?, digits(11..13)?, digits(14..16)?, digits(17..19)?);
    if b[4] != b':' && b[4] != b'-' {
        return None;
    }
    let year: u32 = y.parse().ok()?;
    let month: u32 = mo.parse().ok()?;
    let day: u32 = d.parse().ok()?;
    if !(1900..=2200).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(format!("{y}-{mo}-{d} {h}:{mi}:{s}"))
}

/// Header-only analysis of an image file.
pub fn analyze_image(path: &Path, extension: &str) -> ImageInfo {
    let ext = extension.to_ascii_lowercase();
    let exif = read_exif(path);

    let header_dims = if EXIF_ONLY_EXT.contains(&ext.as_str()) {
        None
    } else {
        image::ImageReader::open(path)
            .ok()
            .and_then(|r| r.with_guessed_format().ok())
            .and_then(|r| r.into_dimensions().ok())
    };
    let (mut w, mut h) = match (header_dims, &exif) {
        (Some((w, h)), _) => (Some(w), Some(h)),
        (None, Some(e)) => (e.width, e.height),
        (None, None) => (None, None),
    };
    if exif.as_ref().is_some_and(|e| e.rotated) {
        std::mem::swap(&mut w, &mut h);
    }
    let orientation = match (w, h) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some(Orientation::from_dimensions(w, h)),
        _ => None,
    };
    ImageInfo {
        width: w,
        height: h,
        orientation,
        exif_date: exif.and_then(|e| e.date),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_by_extension() {
        assert_eq!(media_type_for(Some("JPG")), MediaType::Image);
        assert_eq!(media_type_for(Some("pdf")), MediaType::Document);
        assert_eq!(media_type_for(Some("mkv")), MediaType::Video);
        assert_eq!(media_type_for(Some("flac")), MediaType::Audio);
        assert_eq!(media_type_for(Some("msi")), MediaType::App);
        assert_eq!(media_type_for(Some("7z")), MediaType::Archive);
        assert_eq!(media_type_for(Some("xyz")), MediaType::Other);
        assert_eq!(media_type_for(None), MediaType::Other);
    }

    #[test]
    fn exif_dates() {
        assert_eq!(normalize_exif_date("2021:04:08 18:23:19").as_deref(), Some("2021-04-08 18:23:19"));
        assert_eq!(normalize_exif_date("0000:00:00 00:00:00"), None);
        assert_eq!(normalize_exif_date("garbage"), None);
    }

    #[test]
    fn png_orientation_from_header() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hoch.png");
        image::RgbImage::new(30, 60).save(&p).unwrap();
        let info = analyze_image(&p, "png");
        assert_eq!((info.width, info.height), (Some(30), Some(60)));
        assert_eq!(info.orientation, Some(Orientation::Portrait));
        assert_eq!(info.exif_date, None);

        let q = dir.path().join("quer.png");
        image::RgbImage::new(80, 20).save(&q).unwrap();
        assert_eq!(analyze_image(&q, "png").orientation, Some(Orientation::Landscape));
    }

    #[test]
    fn broken_image_is_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("kaputt.jpg");
        std::fs::write(&p, b"not a jpeg").unwrap();
        assert_eq!(analyze_image(&p, "jpg"), ImageInfo::default());
    }
}
