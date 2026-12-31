//! Feature module.

use super::*;

impl App {
    /// Scans every configured folder on the blocking pool. Progress is
    /// published through `scan_progress` and read by the UI.
    pub(super) fn scan(&mut self) -> Task<Message> {
        self.scanning = true;
        self.scan_progress = Arc::new(ScanProgress::default());
        let roots = self.config.media_locations.clone();
        let excluded = self.config.excluded_locations.clone();
        let progress = Arc::clone(&self.scan_progress);
        cosmic::task::future(async move {
            match tokio::task::spawn_blocking(move || {
                media::scan_library(&roots, &excluded, &progress)
            })
            .await
            {
                Ok(items) => Message::Scanned(items),
                Err(_) => Message::ScanError("scan failed".to_string()),
            }
        })
    }

    /// Adds a folder to the draft list. Only existing directories are added;
    /// duplicates are ignored.
    pub(super) fn add_draft_location(&mut self, path: PathBuf) {
        if path.is_dir() && !self.settings.draft.locations.contains(&path) {
            self.settings.draft.locations.push(path);
        }
    }

    /// Shows a toast. The returned task closes it after its timeout.
    pub(super) fn push_toast(&mut self, message: String) -> Task<Message> {
        self.toasts
            .push(Toast::new(message))
            .map(cosmic::Action::App)
    }

    pub(super) fn is_censored(&self, path: &std::path::Path) -> bool {
        self.config.censored.iter().any(|p| p == path)
    }

    /// True when the file is marked as a favourite.
    pub fn is_favourite(&self, path: &std::path::Path) -> bool {
        self.config.favourites.iter().any(|p| p == path)
    }

    /// True when the tile at `index` should draw the small heart badge:
    /// only in Recents, never in the Favourites tab itself.
    pub fn shows_favourite_heart(&self, index: usize) -> bool {
        self.active_tab == Tab::Recents
            && self
                .library
                .items
                .get(index)
                .is_some_and(|item| self.is_favourite(&item.path))
    }

    /// Adds or removes a file from Favourites. The grid is only rebuilt when
    /// the Favourites tab is open (removal changes membership); everywhere else
    /// only the heart overlay changes and the scroll position stays untouched.
    pub(super) fn toggle_favourite(&mut self, index: usize) -> Task<Message> {
        let close = self.close_menu();
        let Some(item) = self.library.items.get(index).cloned() else {
            return close;
        };
        if self.is_favourite(&item.path) {
            self.config.favourites.retain(|p| p != &item.path);
        } else {
            self.config.favourites.push(item.path);
            self.config.favourites.sort();
            self.config.favourites.dedup();
        }
        config::save(&self.config);
        let refresh = if self.active_tab == Tab::Favourites {
            self.refresh_items()
        } else {
            Task::none()
        };
        cosmic::task::batch(vec![close, refresh])
    }

    /// True when the tile at `index` shows only its blurred preview: the file is
    /// censored and the Censored tab is not open.
    pub fn hides_index(&self, index: usize) -> bool {
        self.active_tab != Tab::Censored
            && self
                .library
                .items
                .get(index)
                .is_some_and(|item| self.is_censored(&item.path))
    }

    /// Makes the blurred 4×4 preview of each file, on the blocking pool.
    pub(super) fn blur_task(items: Vec<MediaItem>) -> Task<Message> {
        cosmic::task::future(async move {
            let list = tokio::task::spawn_blocking(move || blur_all(items))
                .await
                .unwrap_or_default();
            Message::BlurReady(list)
        })
    }

    pub(super) fn add_draft_excluded(&mut self, path: PathBuf) {
        if path.is_dir() && !self.settings.draft.excluded.contains(&path) {
            self.settings.draft.excluded.push(path);
        }
    }

    /// Censors a file. A PIN must exist first, or the file could never be unlocked.
    pub(super) fn censor(&mut self, index: usize) -> Task<Message> {
        let close = self.close_menu();
        let Some(item) = self.library.items.get(index).cloned() else {
            return close;
        };
        if self.config.pin.is_none() {
            let toast =
                self.push_toast("Set a PIN in Settings before marking files private".to_string());
            return cosmic::task::batch(vec![close, toast]);
        }
        if !self.is_censored(&item.path) {
            self.config.censored.push(item.path.clone());
            self.config.censored.sort();
            config::save(&self.config);
        }
        // In Recents the item stays in the grid, only its tile blurs; rebuilding
        // the grid there would disturb the scroll position for no reason.
        let refresh = if self.active_tab == Tab::Censored {
            self.refresh_items()
        } else {
            Task::none()
        };
        cosmic::task::batch(vec![close, Self::blur_task(vec![item]), refresh])
    }

    /// Counts library files without a cached preview, off the UI thread.
    /// The result arrives as `UncachedCounted`.
    pub(super) fn refresh_uncached(&self) -> Task<Message> {
        let items = self.library.all.clone();
        cosmic::task::future(async move {
            let status = tokio::task::spawn_blocking(move || thumbs::status(&items))
                .await
                .unwrap_or_default();
            Message::UncachedCounted(status)
        })
    }

    /// Starts the background scan for identical copies. The result arrives as `CopiesFound`.
    pub(super) fn refresh_copies(&self) -> Task<Message> {
        let files: Vec<(PathBuf, u64)> = self
            .library
            .all
            .iter()
            .map(|item| (item.path.clone(), item.size))
            .collect();
        cosmic::task::future(async move {
            let scan = tokio::task::spawn_blocking(move || {
                let mut folder_media: HashMap<PathBuf, usize> = HashMap::new();
                for (path, _) in &files {
                    if let Some(folder) = path.parent() {
                        *folder_media.entry(folder.to_path_buf()).or_insert(0) += 1;
                    }
                }
                duplicates::CopyScan {
                    groups: duplicates::find_copy_groups(&files),
                    folder_media,
                }
            })
            .await
            .unwrap_or_default();
            Message::CopiesFound(scan)
        })
    }

    /// Rebuilds the visible grid from `library`: applies the duplicate filters and
    /// the sort order. The scroll offset itself never changes; if the list got
    /// shorter the offset is clamped to the new bottom. This means an operation
    /// that only changes metadata, order or visibility never jumps the view.
    pub(super) fn refresh_items(&mut self) -> Task<Message> {
        // The list may reorder or lose items, which would make selection indices
        // point at the wrong files; leave select mode with the old list.
        self.exit_select_mode();
        let found = duplicates::pairs(&self.library.all);
        self.library.duplicate_count = found.len();
        let mut hidden: HashSet<PathBuf> = if self.config.hide_iphone_dupes {
            found.into_iter().map(|p| p.cropped).collect()
        } else {
            HashSet::new()
        };
        self.library.hidden_copies = if self.config.hide_duplicate_copies {
            duplicates::hidden_copies(&self.library.copy_scan)
        } else {
            HashSet::new()
        };
        hidden.extend(self.library.hidden_copies.iter().cloned());
        let mut visible: Vec<MediaItem> = self
            .library
            .all
            .iter()
            .filter(|item| !hidden.contains(&item.path))
            .filter(|item| match self.active_tab {
                Tab::Censored => self.is_censored(&item.path),
                Tab::Favourites => self.is_favourite(&item.path),
                Tab::Recents | Tab::Map => true,
            })
            .cloned()
            .collect();
        media::sort_items(&mut visible, self.config.sort);
        self.refresh_search_labels();
        let terms: Vec<String> = self
            .search
            .query
            .split_whitespace()
            .map(|term| term.to_lowercase())
            .collect();
        self.search.total_count = visible.len();
        self.search.labeled_count = visible
            .iter()
            .filter(|item| self.item_has_label(item))
            .count();
        if !terms.is_empty() {
            visible.retain(|item| self.item_matches_search(item, &terms));
        }
        self.search.match_count = visible.len();
        self.library.items = visible;
        self.clear_loads();
        let target = self
            .gallery
            .pending_scroll
            .take()
            .unwrap_or(self.gallery.scroll_y);
        self.rebuild_layout();
        self.restore_scroll(target)
    }

    /// Removes one item after it was moved to the Trash. The scroll position
    /// stays put, and cached tiles and failure marks shift down past the gap.
    /// Only loads that were in flight restart.
    pub(super) fn remove_item(&mut self, index: usize) -> Task<Message> {
        self.library.items.remove(index);
        // The next item moves into the same slot, under the pointer. iced sends no
        // enter event for that, so keep the slot hovered or Delete stops working.
        self.selection.hovered = (index < self.library.items.len()).then_some(index);
        let shift = |i: usize| if i > index { i - 1 } else { i };
        self.gallery.tiny = std::mem::take(&mut self.gallery.tiny)
            .into_iter()
            .filter(|(i, _)| *i != index)
            .map(|(i, handle)| (shift(i), handle))
            .collect();
        self.gallery.full = std::mem::take(&mut self.gallery.full)
            .into_iter()
            .filter(|(i, _)| *i != index)
            .map(|(i, handle)| (shift(i), handle))
            .collect();
        self.gallery.failed = std::mem::take(&mut self.gallery.failed)
            .into_iter()
            .filter(|&i| i != index)
            .map(shift)
            .collect();
        for load in self.gallery.inflight.values() {
            load.cancel.store(true, Ordering::Relaxed);
        }
        self.gallery.inflight.clear();
        self.rebuild_layout();
        let y = self.gallery.scroll_y;
        self.restore_scroll(y)
    }
}
