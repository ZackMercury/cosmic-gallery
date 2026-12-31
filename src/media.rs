//! Recursive scan for media files, with capture dates.
//!
//! A scan has two phases:
//! 1. Walk the tree and record each file's path, size and timestamps.
//! 2. Find each file's capture time. Files whose path, mtime and size match
//!    the date index reuse the saved value. Everything else is read on
//!    several threads (see `metadata::capture_wall`).
//!
//! The result is sorted newest first.

use crate::cache::{self, DateEntry};
use crate::config::SortOrder;
use crate::metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use walkdir::WalkDir;

/// Video extensions to scan (containers and codecs).
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "mpg", "m4v", "wmv", "flv", "ogv", "3gp",
];

/// Image extensions to scan.
pub const IMAGE_EXTS: &[&str] = &[
    "jpeg", "jpg", "png", "bmp", "exr", "heif", "heic", "avif", "gif", "tiff", "tif", "ico", "tga",
    "qoi", "pnm", "pbm", "hdr", "pfm", "ff",
];

/// One scanned file.
#[derive(Clone, Debug)]
pub struct MediaItem {
    pub path: PathBuf,
    pub is_video: bool,
    /// Modification time, Unix seconds (cache key).
    pub mtime: i64,
    /// Size in bytes (cache key).
    pub size: u64,
    /// Capture time as local wall-clock seconds (see `calendar`).
    pub wall: i64,
}

/// Live counters for the scan, read by the UI while it runs.
#[derive(Default, Debug)]
pub struct ScanProgress {
    /// Files found by the walk. Zero until the walk finishes.
    pub total: AtomicUsize,
    /// Files whose capture time is known.
    pub done: AtomicUsize,
}

/// True when the file extension marks the path as a video file.
pub fn is_video(path: &Path) -> bool {
    let ext = extension(path);
    VIDEO_EXTS.contains(&ext.as_str())
}

/// True when the file extension marks the path as an image file.
pub fn is_image(path: &Path) -> bool {
    let ext = extension(path);
    IMAGE_EXTS.contains(&ext.as_str())
}

/// Lowercased file extension, empty when there is none.
pub fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase()
}

struct Found {
    path: PathBuf,
    is_video: bool,
    mtime: i64,
    size: u64,
    /// Creation time (falls back to modification time), Unix seconds UTC.
    fallback_utc: i64,
}

fn unix_secs(t: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    let t = t.ok()?;
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(e) => i64::try_from(e.duration().as_secs()).ok().map(|s| -s),
    }
}

/// Orders items by capture date, ties broken by path.
pub fn sort_items(items: &mut [MediaItem], order: SortOrder) {
    items.sort_by(|a, b| {
        let by_date = match order {
            SortOrder::Ascending => a.wall.cmp(&b.wall),
            SortOrder::Descending => b.wall.cmp(&a.wall),
        };
        by_date.then_with(|| a.path.cmp(&b.path))
    });
}

/// Scans each folder in `roots` recursively. A file reachable from two folders
/// (one folder inside another) is kept once. Returns media newest first.
/// Builds the library entry for one file, e.g. after it is restored from the Trash.
/// Uses the cached capture date when the file's mtime and size still match.
pub fn item_for(path: &Path) -> Option<MediaItem> {
    let meta = std::fs::metadata(path).ok()?;
    let is_video = is_video(path);
    if !is_video && !is_image(path) {
        return None;
    }
    let mtime = unix_secs(meta.modified()).unwrap_or(0);
    let size = meta.len();
    let index = cache::load_dates();
    let wall = match index.get(path) {
        Some(e) if e.mtime == mtime && e.size == size => e.wall,
        _ => {
            let fallback_utc = unix_secs(meta.created()).unwrap_or(mtime);
            let found = Found {
                path: path.to_path_buf(),
                is_video,
                mtime,
                size,
                fallback_utc,
            };
            capture_walls(
                std::slice::from_ref(&found),
                &index,
                &ScanProgress::default(),
            )[0]
        }
    };
    Some(MediaItem {
        path: path.to_path_buf(),
        is_video,
        mtime,
        size,
        wall,
    })
}

/// Builds the library entry for `path` with `wall` as its capture time and
/// records that date in the date cache, keyed on the file's current mtime and
/// size. Used after the timestamp action rewrote the file in place: the cache
/// keeps the new date even for formats whose old date would otherwise come
/// back from the file's creation time.
pub fn record_wall(path: &Path, wall: i64) -> Option<MediaItem> {
    let meta = std::fs::metadata(path).ok()?;
    let is_video = is_video(path);
    if !is_video && !is_image(path) {
        return None;
    }
    let mtime = unix_secs(meta.modified()).unwrap_or(0);
    let size = meta.len();
    cache::record_date(path, mtime, size, wall);
    Some(MediaItem {
        path: path.to_path_buf(),
        is_video,
        mtime,
        size,
        wall,
    })
}

/// True when `path` is an excluded folder or inside one.
pub fn is_excluded(path: &Path, excluded: &[PathBuf]) -> bool {
    excluded.iter().any(|x| path.starts_with(x))
}

pub fn scan_library(
    roots: &[PathBuf],
    excluded: &[PathBuf],
    progress: &ScanProgress,
) -> Vec<MediaItem> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let walk = roots.iter().flat_map(|root| {
        WalkDir::new(root)
            .into_iter()
            .filter_entry(|e| e.file_name() != "node_modules" && !is_excluded(e.path(), excluded))
            .flatten()
    });
    for entry in walk {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let is_video = is_video(path);
        if !is_video && !is_image(path) {
            continue;
        }
        if !seen.insert(path.to_path_buf()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime = unix_secs(meta.modified()).unwrap_or(0);
        let fallback_utc = unix_secs(meta.created()).unwrap_or(mtime);
        found.push(Found {
            path: path.to_path_buf(),
            is_video,
            mtime,
            size: meta.len(),
            fallback_utc,
        });
    }
    progress.total.store(found.len(), Ordering::Relaxed);

    let index = cache::load_dates();
    let walls = capture_walls(&found, &index, progress);

    let entries: Vec<(&Path, DateEntry)> = found
        .iter()
        .zip(&walls)
        .map(|(f, &wall)| {
            (
                f.path.as_path(),
                DateEntry {
                    mtime: f.mtime,
                    size: f.size,
                    wall,
                },
            )
        })
        .collect();
    cache::save_dates(entries.iter().copied());

    let mut items: Vec<MediaItem> = found
        .into_iter()
        .zip(walls)
        .map(|(f, wall)| MediaItem {
            path: f.path,
            is_video: f.is_video,
            mtime: f.mtime,
            size: f.size,
            wall,
        })
        .collect();
    sort_items(&mut items, SortOrder::Descending);
    items
}

/// Capture time for each file, in input order. Cached values are reused
/// when path, mtime and size still match. Other files are read on up to
/// eight threads.
fn capture_walls(
    found: &[Found],
    index: &std::collections::HashMap<PathBuf, DateEntry>,
    progress: &ScanProgress,
) -> Vec<i64> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    let mut walls = vec![0i64; found.len()];
    if found.is_empty() {
        return walls;
    }
    let chunk = found.len().div_ceil(threads);
    std::thread::scope(|scope| {
        for (fchunk, wchunk) in found.chunks(chunk).zip(walls.chunks_mut(chunk)) {
            scope.spawn(move || {
                for (f, wall) in fchunk.iter().zip(wchunk.iter_mut()) {
                    *wall = match index.get(&f.path) {
                        Some(e) if e.mtime == f.mtime && e.size == f.size => e.wall,
                        _ => metadata::capture_wall(&f.path, f.is_video, f.fallback_utc),
                    };
                    progress.done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    walls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_are_case_insensitive() {
        assert!(is_image(Path::new("/x/IMG_0004.HEIC")));
        assert!(is_video(Path::new("/x/clip.MP4")));
        assert!(!is_image(Path::new("/x/readme.txt")));
    }

    #[test]
    fn record_wall_replaces_the_cached_date() {
        let dir = std::env::temp_dir().join(format!("cosmic-gallery-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plain.png");
        image::RgbaImage::new(4, 4)
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();

        // A private cache dir, so the real date index is not touched.
        let cache = dir.join("cache");
        std::env::set_var("XDG_CACHE_HOME", &cache);

        // A PNG with no date metadata would fall back to the file's creation
        // time. Stamping writes the file times; record_wall stores the date the
        // gallery should show in the cache, keyed on the new mtime and size.
        let want = crate::calendar::wall_from_parts(2009, 5, 6, 7, 8, 9);
        crate::stamp::set_capture_time(&path, false, want).unwrap();
        let item = record_wall(&path, want).expect("item");
        assert_eq!(item.wall, want);
        assert_eq!(item.mtime, crate::calendar::local_wall_to_utc(want));

        // Looking the file up again (and any later scan) reuses the cached date.
        let again = item_for(&path).expect("lookup");
        assert_eq!(again.wall, want);
        assert_eq!((again.mtime, again.size), (item.mtime, item.size));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod exclusion_tests {
    use super::*;

    #[test]
    fn excluded_folder_and_its_children_are_skipped() {
        let excluded = vec![PathBuf::from("/media/lib/Trips/Tmp")];
        assert!(is_excluded(Path::new("/media/lib/Trips/Tmp"), &excluded));
        assert!(is_excluded(
            Path::new("/media/lib/Trips/Tmp/a/b.jpg"),
            &excluded
        ));
        assert!(!is_excluded(
            Path::new("/media/lib/Trips/Tmpx/b.jpg"),
            &excluded
        ));
        assert!(!is_excluded(Path::new("/media/lib/Trips/b.jpg"), &excluded));
    }
}
