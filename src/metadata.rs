//! Capture-date extraction ("when was this photo/video taken").
//!
//! Lookup order, first hit wins:
//! 1. Video: ffprobe `creation_time` (container or stream tag). MP4/MOV
//!    store 1904-01-01 as an "unset" value, so years before 1971 are ignored.
//! 2. EXIF `DateTimeOriginal`, `DateTimeDigitized`, `DateTime` via kamadak-exif.
//!    That covers JPEG, TIFF, PNG (eXIf chunk), WebP, HEIF/HEIC and AVIF.
//! 3. Text metadata in the first 256 KiB of the file:
//!    - XMP (`xmp:CreateDate`, `exif:DateTimeOriginal`, `photoshop:DateCreated`).
//!      XMP is embedded as plain text in PNG, GIF, WebP, JPEG and others.
//!    - OpenEXR header attribute `capDate`.
//!    - PNG `tEXt`/`iTXt` keyword `Creation Time`.
//! 4. File creation time (`statx` birth time), then modification time.
//!
//! Formats with no capture-date convention (BMP, ICO, TGA, QOI, PNM, HDR, PFM,
//! most GIFs) reach step 4.

use crate::calendar::{self, Stamp};
use crate::media;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};

/// Bytes read from the start of a file when searching for text metadata.
const HEAD_BYTES: u64 = 256 * 1024;
/// Extensions where kamadak-exif knows the container.
const EXIF_EXTS: &[&str] = &[
    "jpg", "jpeg", "tif", "tiff", "png", "webp", "heif", "heic", "avif",
];
/// First year a video tag can carry; MP4 uses 1904 for "not set".
const VIDEO_MIN_YEAR: i64 = 1971;

/// Capture wall-clock time (see [`calendar`]) for one media file.
///
/// `fallback_utc` is the file creation time (or modification time) in Unix
/// seconds, used only when the file carries no capture date.
pub fn capture_wall(path: &Path, is_video: bool, fallback_utc: i64) -> i64 {
    let found = if is_video {
        video_creation(path)
    } else {
        exif_capture(path).or_else(|| head_capture(path))
    };
    found.unwrap_or_else(|| calendar::utc_to_local_wall(fallback_utc))
}

fn to_wall(stamp: Stamp) -> i64 {
    match stamp {
        Stamp::Naive(wall) => wall,
        Stamp::Absolute(utc) => calendar::utc_to_local_wall(utc),
    }
}

fn exif_capture(path: &Path) -> Option<i64> {
    if !EXIF_EXTS.contains(&media::extension(path).as_str()) {
        return None;
    }
    let file = File::open(path).ok()?;
    let exif = exif::Reader::new()
        .read_from_container(&mut BufReader::new(file))
        .ok()?;
    [
        exif::Tag::DateTimeOriginal,
        exif::Tag::DateTimeDigitized,
        exif::Tag::DateTime,
    ]
    .into_iter()
    .find_map(|tag| {
        let field = exif.get_field(tag, exif::In::PRIMARY)?;
        let exif::Value::Ascii(parts) = &field.value else {
            return None;
        };
        let dt = exif::DateTime::from_ascii(parts.first()?).ok()?;
        let wall = calendar::wall_from_parts(
            i64::from(dt.year),
            u32::from(dt.month),
            u32::from(dt.day),
            u32::from(dt.hour),
            u32::from(dt.minute),
            u32::from(dt.second),
        );
        (calendar::year_of(wall) >= 1900).then_some(wall)
    })
}

/// Reads the first [`HEAD_BYTES`] of a file.
fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path)
        .ok()?
        .take(HEAD_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

fn head_capture(path: &Path) -> Option<i64> {
    let head = read_head(path)?;
    xmp_capture(&head)
        .or_else(|| exr_cap_date(&head))
        .or_else(|| png_creation_time(&head))
        .map(to_wall)
}

/// XMP value for a property, covering both attribute (`ns:Name="v"`) and
/// element (`<ns:Name>v</ns:Name>`) forms.
fn xmp_value<'a>(head: &'a [u8], key: &[u8]) -> Option<&'a str> {
    let at = head.windows(key.len()).position(|w| w == key)? + key.len();
    let rest = &head[at..];
    let start = rest
        .iter()
        .position(|c| !matches!(c, b'=' | b'"' | b'\'' | b'>' | b' ' | b'\t' | b'\r' | b'\n'))?;
    let len = rest[start..]
        .iter()
        .position(|c| matches!(c, b'"' | b'\'' | b'<'))
        .unwrap_or(rest.len() - start)
        .min(64);
    std::str::from_utf8(&rest[start..start + len]).ok()
}

fn xmp_capture(head: &[u8]) -> Option<Stamp> {
    [
        &b"xmp:CreateDate"[..],
        b"exif:DateTimeOriginal",
        b"photoshop:DateCreated",
    ]
    .into_iter()
    .find_map(|key| calendar::parse_stamp(xmp_value(head, key)?))
}

/// OpenEXR header attribute layout: `name\0type\0 i32-size value`.
fn exr_cap_date(head: &[u8]) -> Option<Stamp> {
    let key = b"capDate\0string\0";
    let at = head.windows(key.len()).position(|w| w == key)? + key.len();
    let size_bytes: [u8; 4] = head.get(at..at + 4)?.try_into().ok()?;
    let size = i32::from_le_bytes(size_bytes).clamp(0, 64) as usize;
    let value = std::str::from_utf8(head.get(at + 4..at + 4 + size)?).ok()?;
    calendar::parse_stamp(value.trim_end_matches('\0'))
}

/// PNG `tEXt`/`iTXt` keyword `Creation Time`. Its value is text after the
/// keyword's NUL; iTXt's compression and language fields are NULs, so
/// skipping NULs reaches the text in both chunk types.
fn png_creation_time(head: &[u8]) -> Option<Stamp> {
    let key = b"Creation Time\0";
    let at = head.windows(key.len()).position(|w| w == key)? + key.len();
    let rest: Vec<u8> = head[at..]
        .iter()
        .copied()
        .skip_while(|&c| c == 0)
        .take_while(|&c| (0x20..0x7f).contains(&c))
        .take(64)
        .collect();
    calendar::parse_stamp(std::str::from_utf8(&rest).ok()?)
}

fn video_creation(path: &Path) -> Option<i64> {
    let out = Command::new(crate::tools::program("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "format_tags=creation_time:stream_tags=creation_time",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| calendar::parse_stamp(line).map(to_wall))
        .find(|&wall| calendar::year_of(wall) >= VIDEO_MIN_YEAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmp_attribute_and_element_forms() {
        let attr = br#"<x:xmpmeta><rdf:Description xmp:CreateDate="2021-05-06T07:08:09+02:00"/>"#;
        assert_eq!(
            xmp_value(attr, b"xmp:CreateDate"),
            Some("2021-05-06T07:08:09+02:00")
        );
        let elem = b"<xmp:CreateDate>2020-01-02T03:04:05Z</xmp:CreateDate>";
        assert_eq!(
            xmp_value(elem, b"xmp:CreateDate"),
            Some("2020-01-02T03:04:05Z")
        );
        assert!(xmp_capture(attr).is_some());
    }

    #[test]
    fn exr_cap_date_attribute() {
        let value = b"2019:08:07 06:05:04";
        let mut head = b"capDate\0string\0".to_vec();
        head.extend_from_slice(&(value.len() as i32).to_le_bytes());
        head.extend_from_slice(value);
        assert_eq!(
            exr_cap_date(&head),
            Some(Stamp::Naive(calendar::wall_from_parts(2019, 8, 7, 6, 5, 4)))
        );
    }

    #[test]
    fn png_text_creation_time() {
        let mut head = b"\x89PNG....tEXt".to_vec();
        head.extend_from_slice(b"Creation Time\0Fri, 02 Jan 2026 10:20:30 +0000");
        assert_eq!(
            png_creation_time(&head),
            Some(Stamp::Absolute(calendar::wall_from_parts(
                2026, 1, 2, 10, 20, 30
            )))
        );
    }
}
