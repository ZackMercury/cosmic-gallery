//! Feature module.

use super::*;

impl App {
    /// True when the selected search engine is installed and a search sidebar
    /// (and header magnifier button) may be shown.
    pub fn search_available(&self) -> bool {
        self.config.search_engine != SearchEngine::None
            && labeling::installed(self.config.search_engine)
    }

    /// Loads any label records appended since the last call for the active
    /// search engine. Returns true when new records were added.
    pub(super) fn refresh_search_labels(&mut self) -> bool {
        let engine = self.config.search_engine;
        if engine != self.search.labels_engine {
            self.search.labels.clear();
            self.search.labels_offset = 0;
            self.search.labels_engine = engine;
        }
        if engine == SearchEngine::None {
            return false;
        }
        let len = std::fs::metadata(labeling::labels_path())
            .map(|m| m.len())
            .unwrap_or(0);
        if len < self.search.labels_offset {
            self.search.labels.clear();
            self.search.labels_offset = 0;
        }
        let (entries, offset) = labeling::read_label_entries(engine, self.search.labels_offset);
        self.search.labels_offset = offset;
        let added = !entries.is_empty();
        for (path, entry) in entries {
            self.search.labels.insert(path, entry);
        }
        added
    }

    /// Tags stored for an item with the active search engine, if any.
    pub fn tags_for_item(&self, item: &MediaItem) -> &[String] {
        let key = item.path.to_string_lossy();
        match self.search.labels.get(key.as_ref()) {
            Some(entry) if entry.mtime == item.mtime && entry.size == item.size => &entry.tags,
            _ => &[],
        }
    }

    pub(super) fn item_has_label(&self, item: &MediaItem) -> bool {
        let key = item.path.to_string_lossy();
        self.search
            .labels
            .get(key.as_ref())
            .is_some_and(|entry| entry.mtime == item.mtime && entry.size == item.size)
    }

    /// True when every search term appears in at least one of the item's tags.
    pub(super) fn item_matches_search(&self, item: &MediaItem, terms: &[String]) -> bool {
        let key = item.path.to_string_lossy();
        let Some(entry) = self.search.labels.get(key.as_ref()) else {
            return false;
        };
        if entry.mtime != item.mtime || entry.size != item.size {
            return false;
        }
        terms
            .iter()
            .all(|term| entry.tags.iter().any(|tag| tag.contains(term.as_str())))
    }

    /// Starts a fresh labeling worker for `engine` with a new control instance.
    pub(super) fn start_label_worker(&mut self, engine: SearchEngine) -> Task<Message> {
        if !labeling::installed(engine) {
            return self.push_toast("Install the search engine first".to_string());
        }
        if self.labeling.label.alive.load(Ordering::Relaxed)
            && labeling::is_active(self.labeling.label.state())
        {
            return Task::none();
        }
        self.labeling.next_label_id += 1;
        let id = self.labeling.next_label_id;
        self.labeling.pending_engine = None;
        let ctrl = Arc::new(labeling::LabelControl::new(id, LabelRunState::Running));
        ctrl.alive.store(true, Ordering::Relaxed);
        self.labeling.label = Arc::clone(&ctrl);
        self.config.search_engine = engine;
        self.config.label_state = LabelRunState::Running;
        config::save(&self.config);
        let items = self.library.all.clone();
        let video = labeling::VideoPolicy::from_settings(
            self.config.video_label_mode,
            self.config.video_sample_secs,
            self.config.video_max_frames,
        );
        cosmic::task::future(async move {
            let _ = tokio::task::spawn_blocking(move || {
                labeling::run_worker(engine, items, ctrl, video)
            })
            .await;
            Message::LabelWorkerExited(id)
        })
    }

    /// Opens or closes the left search sidebar, keeping the gallery's top item
    /// in place while the viewport width changes.
    pub(super) fn set_sidebar_open(&mut self, open: bool) -> Task<Message> {
        let open = open && self.search_available();
        if self.search.open == open {
            return Task::none();
        }
        self.search.open = open;
        if self.active_tab == Tab::Map || self.library.items.is_empty() {
            return Task::none();
        }
        let top_item = self
            .gallery
            .layout
            .items_in(self.gallery.scroll_y, self.gallery.viewport_h)
            .start;
        self.recompute_columns();
        self.relayout_keeping(top_item)
    }

    /// Window width available to the gallery, less the sidebar when open.
    pub(super) fn content_width(&self) -> f64 {
        let sidebar = if self.search.open { SIDEBAR_W } else { 0.0 };
        (self.gallery.window_w - sidebar).max(1.0)
    }

    /// Stops any active labeling worker without starting a new one. Used
    /// before clearing or rebuilding label data.
    pub(super) fn stop_active_label_job(&mut self) {
        if self.labeling.label.alive.load(Ordering::Relaxed)
            || labeling::is_active(self.labeling.label.state())
        {
            self.labeling.label.request_stop();
            if matches!(
                self.config.label_state,
                LabelRunState::Running | LabelRunState::Paused
            ) {
                self.config.label_state = LabelRunState::Stopped;
                config::save(&self.config);
            }
        }
    }

    /// Drops the in-memory tag index so it is reloaded from `labels.jsonl`.
    pub(super) fn reset_search_label_cache(&mut self) {
        self.search.labels.clear();
        self.search.labels_offset = 0;
        self.search.labels_engine = SearchEngine::None;
    }

    /// Moves the persisted label state when the worker finished or failed.
    pub(super) fn sync_label_state(&mut self) -> Task<Message> {
        let state = self.labeling.label.state();
        if state == LabelRunState::Idle && self.config.label_state != LabelRunState::Idle {
            self.config.label_state = LabelRunState::Idle;
            config::save(&self.config);
            let text = if self.labeling.label.total.load(Ordering::Relaxed) == 0 {
                "No media to label".to_string()
            } else {
                "Labeling finished".to_string()
            };
            return self.push_toast(text);
        }
        if state == LabelRunState::Stopped
            && matches!(
                self.config.label_state,
                LabelRunState::Running | LabelRunState::Paused
            )
        {
            self.config.label_state = LabelRunState::Stopped;
            config::save(&self.config);
            if let Some(error) = self.labeling.label.error() {
                return self.push_toast(format!("Labeling failed: {error}"));
            }
        }
        Task::none()
    }
}
