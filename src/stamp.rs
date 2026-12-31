//! Changing a file's capture time in place: the EXIF date fields that the
//! gallery reads for photos, `creation_time` for MP4/MOV videos, and the file's
//! own times.
//!
//! Only fixed-length values are overwritten. EXIF dates are 19 ASCII characters
//! (`2026:01:02 03:04:05`) and the BMFF time fields are fixed width, so no
//! offsets shift and the rest of the file stays untouched.

use crate::calendar;
use crate::media;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Bytes written into a file at `offset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub offset: u64,
    pub bytes: Vec<u8>,
}

/// EXIF tags that hold a date: IFD0 `DateTime`, and the Exif IFD's
/// `DateTimeOriginal` and `DateTimeDigitized`.
const TAG_DATE_TIME: u16 = 0x0132;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;
const TAG_DATE_TIME_DIGITIZED: u16 = 0x9004;
const TYPE_ASCII: u16 = 2;
const TYPE_LONG: u16 = 4;
/// Length of every EXIF date value.
const EXIF_DATE_LEN: usize = 19;
/// Seconds from the ISO BMFF epoch (1904-01-01) to the Unix epoch.
const BMFF_EPOCH: i64 = 2_082_844_800;
/// Image extensions that may carry an EXIF block.
const EXIF_EXTS: &[&str] = &[
    "jpg", "jpeg", "tif", "tiff", "png", "webp", "heic", "heif", "avif",
];
/// Video containers whose creation time is an ISO BMFF header field.
const BMFF_EXTS: &[&str] = &["mp4", "mov", "m4v", "3gp"];
/// Files larger than this are not read into memory for an EXIF rewrite.
const MAX_EXIF_FILE: u64 = 512 * 1024 * 1024;

/// Formats a wall-clock value as an EXIF date, `2026:01:02 03:04:05`.
pub fn exif_date(wall: i64) -> String {
    let (year, month, day) = calendar::civil_from_days(wall.div_euclid(86_400));
    let seconds = wall.rem_euclid(86_400);
    format!(
        "{year:04}:{month:02}:{day:02} {:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

/// Sets the capture time of `path` to the local wall-clock time `wall`:
/// - the EXIF date fields for image formats that carry EXIF,
/// - the `mvhd`/`tkhd`/`mdhd` creation times for MP4/MOV videos,
/// - and the file's own access and modification times.
///
/// Formats whose capture date comes from metadata this does not rewrite (for
/// example XMP) still get the file times; the gallery keeps showing their old
/// date.
pub fn set_capture_time(path: &Path, is_video: bool, wall: i64) -> Result<(), String> {
    let utc = calendar::local_wall_to_utc(wall);
    let ext = media::extension(path);
    if is_video {
        if BMFF_EXTS.contains(&ext.as_str()) {
            let patches = video_date_patches(path, utc).map_err(|e| e.to_string())?;
            apply_patches(path, &patches).map_err(|e| e.to_string())?;
        }
    } else if EXIF_EXTS.contains(&ext.as_str()) {
        let small = std::fs::metadata(path)
            .map(|m| m.len() <= MAX_EXIF_FILE)
            .unwrap_or(false);
        if small {
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let patches = exif_date_patches(&bytes, &exif_date(wall));
            apply_patches(path, &patches).map_err(|e| e.to_string())?;
        }
    }
    set_file_times(path, utc).map_err(|e| e.to_string())
}

/// Writes each patch at its offset. Only the patched bytes are written.
pub fn apply_patches(path: &Path, patches: &[Patch]) -> std::io::Result<()> {
    if patches.is_empty() {
        return Ok(());
    }
    let mut file = OpenOptions::new().write(true).open(path)?;
    for patch in patches {
        file.seek(SeekFrom::Start(patch.offset))?;
        file.write_all(&patch.bytes)?;
    }
    file.sync_all()
}

/// Sets the access and modification times of `path` to `utc_secs` (Unix UTC).
pub fn set_file_times(path: &Path, utc_secs: i64) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains NUL"))?;
    let times = [
        libc::timespec {
            tv_sec: utc_secs as libc::time_t,
            tv_nsec: 0,
        },
        libc::timespec {
            tv_sec: utc_secs as libc::time_t,
            tv_nsec: 0,
        },
    ];
    // SAFETY: c_path is NUL-terminated and `times` holds two valid timespecs.
    let rc = unsafe { libc::utimensat(libc::AT_FDCWD, c_path.as_ptr(), times.as_ptr(), 0) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[derive(Clone, Copy)]
enum Order {
    Little,
    Big,
}

impl Order {
    fn u16(self, bytes: &[u8], at: usize) -> Option<u16> {
        let raw: [u8; 2] = bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match self {
            Order::Little => u16::from_le_bytes(raw),
            Order::Big => u16::from_be_bytes(raw),
        })
    }

    fn u32(self, bytes: &[u8], at: usize) -> Option<u32> {
        let raw: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match self {
            Order::Little => u32::from_le_bytes(raw),
            Order::Big => u32::from_be_bytes(raw),
        })
    }
}

struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    value: u32,
}

/// Reads the entries of one TIFF IFD at `offset` (relative to the TIFF header).
fn ifd_entries(bytes: &[u8], tiff: usize, order: Order, offset: u32) -> Option<Vec<Entry>> {
    let start = tiff.checked_add(usize::try_from(offset).ok()?)?;
    let count = order.u16(bytes, start)?;
    let mut entries = Vec::with_capacity(usize::from(count));
    for i in 0..usize::from(count) {
        let at = start.checked_add(2 + i * 12)?;
        entries.push(Entry {
            tag: order.u16(bytes, at)?,
            typ: order.u16(bytes, at + 2)?,
            count: order.u32(bytes, at + 4)?,
            value: order.u32(bytes, at + 8)?,
        });
    }
    Some(entries)
}

/// A patch for an ASCII date entry, when it is long enough to hold a date.
fn date_patch(bytes: &[u8], tiff: usize, entry: &Entry, stamp: &[u8], out: &mut Vec<Patch>) {
    if entry.typ != TYPE_ASCII || entry.count < EXIF_DATE_LEN as u32 {
        return;
    }
    let Some(start) = usize::try_from(entry.value)
        .ok()
        .and_then(|v| tiff.checked_add(v))
    else {
        return;
    };
    if start
        .checked_add(EXIF_DATE_LEN)
        .is_none_or(|end| end > bytes.len())
    {
        return;
    }
    out.push(Patch {
        offset: start as u64,
        bytes: stamp.to_vec(),
    });
}

/// Collects the date patches of one TIFF header (`II*\0` or `MM\0*` at `tiff`).
fn tiff_patches(bytes: &[u8], tiff: usize, order: Order, stamp: &[u8], out: &mut Vec<Patch>) {
    let Some(ifd0_offset) = order.u32(bytes, tiff + 4) else {
        return;
    };
    let Some(ifd0) = ifd_entries(bytes, tiff, order, ifd0_offset) else {
        return;
    };
    for entry in &ifd0 {
        if entry.tag == TAG_DATE_TIME {
            date_patch(bytes, tiff, entry, stamp, out);
        } else if entry.tag == TAG_EXIF_IFD && entry.typ == TYPE_LONG {
            let Some(exif) = ifd_entries(bytes, tiff, order, entry.value) else {
                continue;
            };
            for sub in &exif {
                if sub.tag == TAG_DATE_TIME_ORIGINAL || sub.tag == TAG_DATE_TIME_DIGITIZED {
                    date_patch(bytes, tiff, sub, stamp, out);
                }
            }
        }
    }
}

/// Patches for the EXIF date fields found in `bytes`: every `Exif\0\0` block
/// followed by a little- or big-endian TIFF header (JPEG APP1, the Exif item of
/// HEIC/AVIF, WebP and PNG eXIf). `stamp` must be `YYYY:MM:DD HH:MM:SS`.
pub fn exif_date_patches(bytes: &[u8], stamp: &str) -> Vec<Patch> {
    const MAGIC: &[u8] = b"Exif\0\0";
    let stamp = stamp.as_bytes();
    let mut out = Vec::new();
    if stamp.len() != EXIF_DATE_LEN {
        return out;
    }
    let mut at = 0usize;
    while at + MAGIC.len() <= bytes.len() {
        let Some(rel) = bytes[at..].windows(MAGIC.len()).position(|w| w == MAGIC) else {
            break;
        };
        let tiff = at + rel + MAGIC.len();
        at = tiff;
        let order = match (bytes.get(tiff), bytes.get(tiff + 1)) {
            (Some(b'I'), Some(b'I')) => Order::Little,
            (Some(b'M'), Some(b'M')) => Order::Big,
            _ => continue,
        };
        if order.u16(bytes, tiff + 2) != Some(42) {
            continue;
        }
        tiff_patches(bytes, tiff, order, stamp, &mut out);
    }
    out
}

/// Patches for the `creation_time` of the `mvhd`, `tkhd` and `mdhd` boxes of
/// an MP4/MOV file — the fields ffprobe reports as `creation_time`.
pub fn video_date_patches(path: &Path, utc_secs: i64) -> std::io::Result<Vec<Patch>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut out = Vec::new();
    let mut off = 0u64;
    while off.saturating_add(8) <= len {
        file.seek(SeekFrom::Start(off))?;
        let mut header = [0u8; 16];
        if read_full(&mut file, &mut header[..8])? < 8 {
            break;
        }
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = [header[4], header[5], header[6], header[7]];
        let (size, header_len) = if size32 == 1 {
            if read_full(&mut file, &mut header[8..16])? < 8 {
                break;
            }
            (u64::from_be_bytes(header[8..16].try_into().unwrap()), 16u64)
        } else if size32 == 0 {
            (len.saturating_sub(off), 8u64)
        } else {
            (u64::from(size32), 8u64)
        };
        if size < header_len || off.saturating_add(size) > len {
            break;
        }
        if &kind == b"moov" {
            // The movie box holds the header boxes and is small next to the media.
            let payload = size - header_len;
            if payload <= MAX_EXIF_FILE {
                let mut moov = vec![0u8; payload as usize];
                file.seek(SeekFrom::Start(off + header_len))?;
                if read_full(&mut file, &mut moov)? == moov.len() {
                    walk_moov(&moov, 0, moov.len(), off + header_len, utc_secs, &mut out);
                }
            }
        }
        off = off.saturating_add(size);
    }
    Ok(out)
}

fn read_full(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        match file.read(&mut buf[done..])? {
            0 => break,
            n => done += n,
        }
    }
    Ok(done)
}

/// Walks the boxes inside the movie box, recursing into containers, and adds a
/// patch for the creation time of each header box it finds.
fn walk_moov(data: &[u8], start: usize, end: usize, base: u64, utc: i64, out: &mut Vec<Patch>) {
    let mut off = start;
    while off + 8 <= end {
        let Some(head) = data.get(off..off + 8) else {
            break;
        };
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = [head[4], head[5], head[6], head[7]];
        let (size, header_len) = if size32 == 1 {
            let Some(b) = data.get(off + 8..off + 16) else {
                break;
            };
            (u64::from_be_bytes(b.try_into().unwrap()), 16usize)
        } else if size32 == 0 {
            ((end - off) as u64, 8usize)
        } else {
            (u64::from(size32), 8usize)
        };
        let Ok(size) = usize::try_from(size) else {
            break;
        };
        if size < header_len || off.saturating_add(size) > end {
            break;
        }
        match &kind {
            b"moov" | b"trak" | b"mdia" => {
                walk_moov(data, off + header_len, off + size, base, utc, out);
            }
            b"mvhd" | b"tkhd" | b"mdhd" => {
                if let Some(patch) = creation_patch(data, off + header_len, base, utc) {
                    out.push(patch);
                }
            }
            _ => {}
        }
        off += size;
    }
}

/// The creation time field of a `mvhd`/`tkhd`/`mdhd` payload (version 0: 32-bit
/// seconds since 1904, version 1: 64-bit).
fn creation_patch(data: &[u8], payload: usize, base: u64, utc: i64) -> Option<Patch> {
    let version = *data.get(payload)?;
    let at = payload.checked_add(4)?; // version and flags come first
    let since_1904 = utc.checked_add(BMFF_EPOCH)?;
    match version {
        0 => {
            let value = u32::try_from(since_1904).ok()?;
            data.get(at..at + 4)?;
            Some(Patch {
                offset: base.checked_add(at as u64)?,
                bytes: value.to_be_bytes().to_vec(),
            })
        }
        1 => {
            let value = u64::try_from(since_1904).ok()?;
            data.get(at..at + 8)?;
            Some(Patch {
                offset: base.checked_add(at as u64)?,
                bytes: value.to_be_bytes().to_vec(),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata;

    const HEIC: &str = "/media/dreamingmadness/Data/Media/Phone cup/100APPLE/IMG_0004.HEIC";
    const JPG: &str =
        "/media/dreamingmadness/Data/Media/Games/Armadillo.Run.v1.0.7/Levels/background_8080.jpg";
    const MP4: &str = "/media/dreamingmadness/Data/Media/IMG_7841.MP4";

    fn temp_copy(src: &str, tag: &str) -> Option<std::path::PathBuf> {
        if !Path::new(src).exists() {
            return None;
        }
        let ext = Path::new(src)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin");
        let dst = std::env::temp_dir().join(format!(
            "cosmic-gallery-stamp-{tag}-{}.{ext}",
            std::process::id()
        ));
        std::fs::copy(src, &dst).ok()?;
        Some(dst)
    }

    #[test]
    fn heic_exif_dates_are_rewritten_in_place() {
        let Some(copy) = temp_copy(HEIC, "heic") else {
            return;
        };
        let want = calendar::wall_from_parts(2019, 8, 7, 6, 5, 4);
        set_capture_time(&copy, false, want).expect("stamp");
        let got = metadata::capture_wall(&copy, false, 0);
        let _ = std::fs::remove_file(&copy);
        assert_eq!(got, want);
    }

    #[test]
    fn jpeg_exif_dates_are_rewritten_in_place() {
        let Some(copy) = temp_copy(JPG, "jpg") else {
            return;
        };
        let want = calendar::wall_from_parts(2018, 12, 31, 23, 59, 58);
        set_capture_time(&copy, false, want).expect("stamp");
        let got = metadata::capture_wall(&copy, false, 0);
        let _ = std::fs::remove_file(&copy);
        assert_eq!(got, want);
    }

    #[test]
    fn mp4_creation_time_is_rewritten() {
        let Some(copy) = temp_copy(MP4, "mp4") else {
            return;
        };
        let utc = 1_577_880_000; // 2020-01-01 12:00:00 UTC
        let want = calendar::utc_to_local_wall(utc);
        set_capture_time(&copy, true, want).expect("stamp");
        let got = metadata::capture_wall(&copy, true, 0);
        let _ = std::fs::remove_file(&copy);
        assert_eq!(got, want);
    }

    #[test]
    fn exif_patches_stay_within_the_file() {
        let Ok(bytes) = std::fs::read(HEIC) else {
            return;
        };
        let patches = exif_date_patches(&bytes, "2019:08:07 06:05:04");
        assert!(!patches.is_empty());
        for patch in &patches {
            assert_eq!(patch.bytes.len(), EXIF_DATE_LEN);
            assert!(patch.offset + EXIF_DATE_LEN as u64 <= bytes.len() as u64);
        }
    }

    #[test]
    fn local_wall_and_utc_round_trip() {
        let wall = calendar::wall_from_parts(2024, 7, 4, 13, 14, 15);
        let utc = calendar::local_wall_to_utc(wall);
        assert_eq!(calendar::utc_to_local_wall(utc), wall);
    }
}
