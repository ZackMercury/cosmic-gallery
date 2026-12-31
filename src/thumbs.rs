//! Thumbnail cache upkeep: find library files whose 50 px preview is missing,
//! and cache them in the background while reporting progress.

use crate::cache;
use crate::decode::{self, LoadKind};
use crate::media::MediaItem;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Progress of a caching run, shared between the job and the UI.
#[derive(Default)]
pub struct Progress {
    pub running: AtomicBool,
    pub done: AtomicUsize,
    pub total: AtomicUsize,
}

/// Library state for the thumbnail cache.
#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    /// Files that still need a preview to be cached.
    pub missing: usize,
    /// Files whose preview cannot be decoded. These are not counted as missing.
    pub failed: usize,
}

/// Counts library files by thumbnail state.
pub fn status(items: &[MediaItem]) -> Status {
    let mut out = Status::default();
    for item in items {
        if cache::tiny_path(&item.path, item.mtime, item.size).exists() {
            continue;
        }
        if cache::failed_path(&item.path, item.mtime, item.size).exists() {
            out.failed += 1;
        } else {
            out.missing += 1;
        }
    }
    out
}

/// Items that need a preview: not cached, and not marked as undecodable.
pub fn uncached(items: &[MediaItem]) -> Vec<MediaItem> {
    items
        .iter()
        .filter(|item| {
            !cache::tiny_path(&item.path, item.mtime, item.size).exists()
                && !cache::failed_path(&item.path, item.mtime, item.size).exists()
        })
        .cloned()
        .collect()
}

/// Caches every missing preview. Uses half the CPU cores and updates `progress`
/// as it goes. Blocks until finished, so call it from a blocking thread.
///
/// A file that fails to decode gets a failure marker, so it is not retried or counted as missing.
pub fn cache_all(items: &[MediaItem], progress: &Progress) {
    let todo = uncached(items);
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(todo.len(), Ordering::Relaxed);
    let threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).max(1))
        .unwrap_or(2);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = todo.get(i) else {
                    break;
                };
                let (tiny, _) = decode::load(item, LoadKind::TinyDecode);
                if tiny.is_none() {
                    cache::mark_failed(&item.path, item.mtime, item.size);
                }
                progress.done.fetch_add(1, Ordering::Relaxed);
            });
        }
    });
    progress.running.store(false, Ordering::Relaxed);
}
