//! On-disk caches under `$XDG_CACHE_HOME/cosmic-gallery` (default `~/.cache/...`):
//!
//! - `thumbs/<xx>/<key>.png`: 50×50 square previews. The key hashes path,
//!   mtime and size, so an edited file gets a new preview.
//! - `dates.tsv`: capture time per file (`mtime size wall path`). A rescan
//!   reuses it, so only new or changed files have their headers read again.

use crate::decode::{Tile, TINY_SIZE};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn root() -> PathBuf {
    crate::paths::cache_dir()
}

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
fn fnv1a(parts: &[&[u8]]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for part in parts {
        for &byte in part.iter().chain(std::iter::once(&0u8)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// Cache file for a file's tiny preview. Keyed on path, mtime and size.
pub fn tiny_path(path: &Path, mtime: i64, size: u64) -> PathBuf {
    let key = fnv1a(&[
        path.as_os_str().as_bytes(),
        mtime.to_string().as_bytes(),
        size.to_string().as_bytes(),
    ]);
    let name = format!("{key:016x}.png");
    root().join("thumbs").join(&name[..2]).join(name)
}

/// Path of an exported copy: `exports/<key>/<name>`. The folder is keyed on
/// path, mtime and size, and `name` keeps the real file name (for example
/// `XVUA7277.mp4`), so a paste creates a file with that name.
pub fn export_path(path: &Path, mtime: i64, size: u64, name: &str) -> PathBuf {
    let key = fnv1a(&[
        path.as_os_str().as_bytes(),
        mtime.to_string().as_bytes(),
        size.to_string().as_bytes(),
    ]);
    root()
        .join("exports")
        .join(format!("{key:016x}"))
        .join(name)
}

/// Marker for a file whose preview could not be decoded. Same key as the preview,
/// with a `.fail` extension, so a changed file (new mtime or size) is tried again.
pub fn failed_path(path: &Path, mtime: i64, size: u64) -> PathBuf {
    tiny_path(path, mtime, size).with_extension("fail")
}

/// Records that the preview for this file could not be decoded.
pub fn mark_failed(path: &Path, mtime: i64, size: u64) {
    let marker = failed_path(path, mtime, size);
    if let Some(dir) = marker.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(marker, b"");
}

/// Reads a cached preview. `None` when absent or unreadable.
pub fn read_tiny(cache_file: &Path) -> Option<Tile> {
    let img = image::ImageReader::open(cache_file)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .to_rgba8();
    if img.width() != TINY_SIZE || img.height() != TINY_SIZE {
        return None;
    }
    Some(Tile::from_rgba(img))
}

/// Writes a preview atomically (temp file, then rename) so concurrent
/// decoders of the same file never leave a half-written PNG.
pub fn write_tiny(cache_file: &Path, tile: &Tile) {
    let Some(dir) = cache_file.parent() else {
        return;
    };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let unique = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let tmp = cache_file.with_extension(format!("tmp{}-{unique}", std::process::id()));
    let Some(img) = tile.to_rgba_image() else {
        return;
    };
    if img.save_with_format(&tmp, image::ImageFormat::Png).is_ok() {
        let _ = fs::rename(&tmp, cache_file);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

/// One entry in the capture-date index.
#[derive(Clone, Copy, Debug)]
pub struct DateEntry {
    pub mtime: i64,
    pub size: u64,
    pub wall: i64,
}

fn dates_path() -> PathBuf {
    root().join("dates.tsv")
}

pub fn load_dates() -> HashMap<PathBuf, DateEntry> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(dates_path()) else {
        return map;
    };
    for line in text.lines() {
        let mut fields = line.splitn(4, '\t');
        let (Some(mtime), Some(size), Some(wall), Some(path)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if let (Ok(mtime), Ok(size), Ok(wall)) = (mtime.parse(), size.parse(), wall.parse()) {
            map.insert(PathBuf::from(path), DateEntry { mtime, size, wall });
        }
    }
    map
}

/// Records the capture date of one file in the index, keyed on its current
/// mtime and size so later scans reuse `wall` instead of reading the file.
/// Used after the timestamp action rewrites a file's date in place: some
/// formats carry no date in their metadata, and their old date would
/// otherwise come back from the file's creation time.
pub fn record_date(path: &Path, mtime: i64, size: u64, wall: i64) {
    let mut index = load_dates();
    index.insert(path.to_path_buf(), DateEntry { mtime, size, wall });
    save_dates(index.iter().map(|(p, e)| (p.as_path(), *e)));
}

/// Rewrites the index with exactly the files of the current scan, which
/// drops entries for deleted files.
pub fn save_dates<'a>(entries: impl Iterator<Item = (&'a Path, DateEntry)>) {
    let path = dates_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    let Ok(file) = fs::File::create(&tmp) else {
        return;
    };
    let mut out = std::io::BufWriter::new(file);
    for (file_path, e) in entries {
        let ok = writeln!(
            out,
            "{}\t{}\t{}\t{}",
            e.mtime,
            e.size,
            e.wall,
            file_path.to_string_lossy()
        );
        if ok.is_err() {
            return;
        }
    }
    if out.flush().is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}
