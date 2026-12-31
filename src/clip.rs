//! Clipboard and file operations behind the tile context menu.
//!
//! Two kinds of copy:
//! - **File** writes the converted file into the cache under its real name
//!   (`XVUA7277.mp4`) and puts its path on the clipboard. Pasting in a file
//!   manager creates a copy of that file.
//! - **Chat** puts data that browsers and chat apps paste: `image/png` for
//!   images. For videos it puts the MP4's file path on the clipboard.
//!
//! Everything here blocks (decoding, ffmpeg, `gio`), so callers run it on
//! tokio's blocking pool.

use crate::cache;
use crate::decode;
use crate::media::MediaItem;
use image::{DynamicImage, ImageEncoder};
use std::borrow::Cow;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What goes on the clipboard: one entry per MIME type, all offered together.
#[derive(Clone, Debug)]
pub struct Clip {
    /// Short name for the toast, for example "JPEG file".
    pub label: &'static str,
    pub entries: Vec<(&'static str, Vec<u8>)>,
}

impl cosmic::iced::clipboard::mime::AsMimeTypes for Clip {
    fn available(&self) -> Cow<'static, [String]> {
        Cow::Owned(
            self.entries
                .iter()
                .map(|(mime, _)| mime.to_string())
                .collect(),
        )
    }

    fn as_bytes(&self, mime_type: &str) -> Option<Cow<'static, [u8]>> {
        self.entries
            .iter()
            .find(|(mime, _)| *mime == mime_type)
            .map(|(_, bytes)| Cow::Owned(bytes.clone()))
    }
}

/// Copy as a file: the image as JPEG, or the video as H.264 MP4.
pub fn file_copy(item: &MediaItem) -> Result<Clip, String> {
    if item.is_video {
        let path = file_mp4(item)?;
        Ok(file_clip("H.264 MP4 file", &path))
    } else {
        let path = file_jpeg(item)?;
        Ok(file_clip("JPEG file", &path))
    }
}

/// Copy for chat: a PNG for images, and the MP4 as a file for videos.
pub fn chat_copy(item: &MediaItem) -> Result<Clip, String> {
    if item.is_video {
        let path = file_mp4(item)?;
        Ok(file_clip("MP4 for chat", &path))
    } else {
        let png = encode_png(item)?;
        Ok(Clip {
            label: "image for chat",
            entries: vec![("image/png", png)],
        })
    }
}

/// A clipboard entry that points at a file, so file managers paste the file
/// itself. Both formats are offered: `text/uri-list` (standard) and the
/// GNOME/COSMIC variant.
fn file_clip(label: &'static str, path: &Path) -> Clip {
    let uri = file_uri(path);
    Clip {
        label,
        entries: vec![
            ("text/uri-list", format!("{uri}\r\n").into_bytes()),
            (
                "x-special/gnome-copied-files",
                format!("copy\n{uri}").into_bytes(),
            ),
        ],
    }
}

/// `file://` URI for an absolute path. Bytes outside the URI's unreserved set
/// are percent-encoded.
pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Export path for `item` with the given extension, named after the source file.
fn export_for(item: &MediaItem, ext: &str) -> PathBuf {
    let stem = item
        .path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    cache::export_path(&item.path, item.mtime, item.size, &format!("{stem}.{ext}"))
}

/// Writes `bytes` to `out` through a temporary file, so a half-written export
/// is never left in place.
fn write_atomic(out: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = out.with_extension("part");
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, out).map_err(|e| e.to_string())
}

/// JPEG export of an image (quality 92). Transparent pixels are flattened onto white.
fn file_jpeg(item: &MediaItem) -> Result<PathBuf, String> {
    let out = export_for(item, "jpg");
    if !out.exists() {
        write_atomic(&out, &encode_jpeg(item)?)?;
    }
    Ok(out)
}

fn encode_jpeg(item: &MediaItem) -> Result<Vec<u8>, String> {
    let rgba = decode::full_source(item).ok_or("could not decode the image")?;
    let mut rgb = DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = u32::from(src[3]);
        for c in 0..3 {
            let over_white = u32::from(src[c]) * a + 255 * (255 - a);
            dst[c] = (over_white / 255) as u8;
        }
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 92)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Full-resolution PNG of an image, alpha kept.
fn encode_png(item: &MediaItem) -> Result<Vec<u8>, String> {
    let rgba = decode::full_source(item).ok_or("could not decode the image")?;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// H.264 MP4 export of a video (libx264, CRF 23, AAC audio).
fn file_mp4(item: &MediaItem) -> Result<PathBuf, String> {
    let out = export_for(item, "mp4");
    if out.exists() {
        return Ok(out);
    }
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = out.with_extension("part.mp4");
    let status = Command::new(crate::tools::program("ffmpeg"))
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(&item.path)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(&tmp)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return Err("ffmpeg could not convert this video".to_string());
    }
    fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Moves a file to the Trash, which keeps it recoverable.
pub fn trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// Trash directories to search: the home trash, and `.Trash-<uid>` on each mounted
/// volume. Each entry is (trash directory, base that `Path=` is relative to).
fn trash_roots() -> Vec<(PathBuf, PathBuf)> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push((
            PathBuf::from(home).join(".local/share/Trash"),
            PathBuf::from("/"),
        ));
    }
    let uid = unsafe { libc::getuid() };
    for media in ["/media", "/run/media"] {
        let Ok(users) = fs::read_dir(media) else {
            continue;
        };
        for user in users.flatten() {
            let Ok(mounts) = fs::read_dir(user.path()) else {
                continue;
            };
            for mount in mounts.flatten() {
                let trash = mount.path().join(format!(".Trash-{uid}"));
                if trash.is_dir() {
                    roots.push((trash, mount.path()));
                }
            }
        }
    }
    roots
}

/// Decodes the percent-encoding used in `.trashinfo` `Path=` values.
fn percent_decode(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(byte) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Restores a trashed file to its original location, using the freedesktop Trash
/// layout: `info/<name>.trashinfo` records the original path, `files/<name>` holds
/// the file. Matches on the original path only, and refuses when more than one Trash
/// entry has that path, rather than guessing which one was the recent deletion.
pub fn restore_from_trash(original: &Path) -> Result<(), String> {
    let wanted = original.as_os_str().as_bytes();
    let mut matches: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (trash, base) in trash_roots() {
        let Ok(entries) = fs::read_dir(trash.join("info")) else {
            continue;
        };
        for entry in entries.flatten() {
            let info = entry.path();
            if info.extension().and_then(|e| e.to_str()) != Some("trashinfo") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&info) else {
                continue;
            };
            let Some(encoded) = text.lines().find_map(|l| l.strip_prefix("Path=")) else {
                continue;
            };
            let decoded = percent_decode(encoded);
            let abs = base.join(std::ffi::OsStr::from_bytes(&decoded));
            if abs.as_os_str().as_bytes() != wanted {
                continue;
            }
            let name = info.file_stem().unwrap_or_default();
            matches.push((info.clone(), trash.join("files").join(name)));
        }
    }
    let (info, file) = match matches.as_slice() {
        [] => return Err("the file is no longer in the Trash".to_string()),
        [one] => one.clone(),
        _ => {
            return Err(
                "several Trash entries have this name; restore it from the Trash manually"
                    .to_string(),
            )
        }
    };
    if original.exists() {
        return Err("a file already exists at its original place".to_string());
    }
    if let Some(parent) = original.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if fs::rename(&file, original).is_err() {
        // Different filesystem: copy, and remove the Trash copy only after the copy succeeds.
        fs::copy(&file, original).map_err(|e| e.to_string())?;
        fs::remove_file(&file).map_err(|e| e.to_string())?;
    }
    fs::remove_file(&info).map_err(|e| e.to_string())?;
    Ok(())
}

/// Moves files to the Trash in batches. Returns the paths that are gone (trashed
/// now, or already missing) and how many could not be trashed. `gio` exits
/// non-zero when any file in a batch fails, so the disk decides which files went.
pub fn trash_many(paths: &[PathBuf]) -> (Vec<PathBuf>, Option<String>) {
    let mut gone = Vec::new();
    let mut failed = 0usize;
    for path in paths {
        match trash::delete(path) {
            Ok(()) => gone.push(path.clone()),
            // A file that vanished in the meantime counts as gone.
            Err(_) if !path.exists() => gone.push(path.clone()),
            Err(_) => failed += 1,
        }
    }
    let error = (failed > 0).then(|| format!("{failed} could not be moved to the Trash"));
    (gone, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn item(path: PathBuf, is_video: bool) -> MediaItem {
        let meta = fs::metadata(&path).expect("sample file");
        MediaItem {
            path,
            is_video,
            mtime: 0,
            size: meta.len(),
            wall: 0,
        }
    }

    #[test]
    fn file_uri_encodes_spaces_and_keeps_names() {
        assert_eq!(
            file_uri(Path::new("/home/u/My Clip (1).MOV")),
            "file:///home/u/My%20Clip%20%281%29.MOV"
        );
    }

    #[test]
    fn jpeg_of_a_real_heic_is_a_jpeg() {
        let path =
            PathBuf::from("/media/dreamingmadness/Data/Media/Phone cup/100APPLE/IMG_0004.HEIC");
        if !path.exists() {
            eprintln!("sample HEIC not present; skipping");
            return;
        }
        let bytes = encode_jpeg(&item(path, false)).expect("jpeg");
        assert_eq!(&bytes[..3], &[0xFF, 0xD8, 0xFF], "JPEG SOI marker");
        assert!(bytes.len() > 10_000);
    }

    #[test]
    fn file_copy_of_a_video_is_named_after_the_source() {
        let dir = std::env::temp_dir().join(format!("cg-clip-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("XVUA7277.mkv");
        let status = Command::new(crate::tools::program("ffmpeg"))
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=320x240:rate=25",
                "-c:v",
                "mpeg4",
                "-q:v",
                "5",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        let clip = file_copy(&item(src.clone(), true)).expect("file copy");
        let uri = clip
            .entries
            .iter()
            .find(|(m, _)| *m == "text/uri-list")
            .map(|(_, b)| String::from_utf8(b.clone()).unwrap())
            .expect("uri-list entry");
        assert!(
            uri.starts_with("file://") && uri.ends_with("/XVUA7277.mp4\r\n"),
            "{uri}"
        );
        let exported = PathBuf::from(uri.trim_start_matches("file://").trim_end()); // no spaces in the test path
        let probe = Command::new(crate::tools::program("ffprobe"))
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(&exported)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "h264");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    /// Trashes a scratch file and restores it through `gio`. Nothing is left in the Trash.
    #[test]
    fn trash_then_restore_round_trip() {
        let dir = std::env::temp_dir().join(format!("cg-restore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("restore-me.txt");
        std::fs::write(&file, b"keep me").unwrap();
        trash(&file).expect("gio trash");
        assert!(!file.exists());
        restore_from_trash(&file).expect("gio restore");
        assert_eq!(std::fs::read(&file).unwrap(), b"keep me");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_reports_missing_entry() {
        let missing = std::env::temp_dir().join("cg-never-trashed-zz.txt");
        assert!(restore_from_trash(&missing).is_err());
    }

    /// Non-ASCII names come back escaped from `gio trash --list`; the round trip must still match.
    #[test]
    fn trash_then_restore_non_ascii_name() {
        let dir = std::env::temp_dir().join(format!("cg-restore-u-{}", std::process::id()));
        let sub = dir.join("Семейный фотоальбом");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("234.JPG");
        std::fs::write(&file, b"keep me").unwrap();
        trash(&file).expect("gio trash");
        restore_from_trash(&file).expect("gio restore");
        assert_eq!(std::fs::read(&file).unwrap(), b"keep me");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn percent_decode_handles_utf8() {
        assert_eq!(percent_decode("a%20%D0%A1b"), "a \u{0421}b".as_bytes());
    }
}
