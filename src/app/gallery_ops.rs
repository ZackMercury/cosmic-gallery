//! Feature module.

use super::*;

impl App {
    /// Height of the Settings body: the window, less the dialog's own title,
    /// buttons and padding. The body scrolls inside it.
    pub fn settings_body_height(&self) -> f32 {
        (self.gallery.viewport_h as f32 - 250.0).max(160.0)
    }

    /// Switches to a header tab, keeping each grid tab's scroll position.
    pub(super) fn show_tab(&mut self, tab: Tab) -> Task<Message> {
        let old = self.active_tab;
        if old != Tab::Map {
            self.gallery.saved_scroll.insert(old, self.gallery.scroll_y);
        }
        self.active_tab = tab;
        if let Some((_, id)) = self.tab_ids.iter().find(|(t, _)| *t == tab) {
            self.tabs.activate(*id);
        }
        self.library.items.clear();
        self.clear_loads();
        match tab {
            Tab::Map => {
                self.gallery.pending_scroll = None;
                self.start_map()
            }
            _ => {
                // A tab visited for the first time opens at the top, not at the
                // previous tab's offset.
                self.gallery.pending_scroll =
                    Some(self.gallery.saved_scroll.get(&tab).copied().unwrap_or(0.0));
                self.refresh_items()
            }
        }
    }

    /// Drops every decoded tile and cancels pending loads. Needed whenever the
    /// list of items changes, because tiles are cached by index.
    pub(super) fn clear_loads(&mut self) {
        self.gallery.failed.clear();
        self.gallery.tiny.clear();
        self.gallery.full.clear();
        for load in self.gallery.inflight.values() {
            load.cancel.store(true, Ordering::Relaxed);
        }
        self.gallery.inflight.clear();
    }

    /// Scrolls the gallery to an absolute offset.
    pub(super) fn scroll_to_offset(&self, y: f64) -> Task<Message> {
        iced::widget::scrollable::scroll_to::<Action<Message>>(
            gallery::scroll_id(),
            iced::widget::scrollable::AbsoluteOffset {
                x: None,
                y: Some(y as f32),
            },
        )
    }

    /// Sets the logical scroll position to `y` (clamped to the current layout)
    /// and makes the scrollable follow it, both now and one frame later. The
    /// second pass matters when an operation rebuilt the gallery's widget
    /// subtree: widget operations from `update` run on the previous frame's
    /// tree, so the delayed pass lands on the rebuilt scrollable.
    pub(super) fn restore_scroll(&mut self, y: f64) -> Task<Message> {
        let max_y = (self.gallery.layout.total() - self.gallery.viewport_h).max(0.0);
        let target = y.clamp(0.0, max_y);
        self.gallery.scroll_y = target;
        self.gallery.scroll_restore = Some(target);
        let delayed = cosmic::task::future(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            Message::ScrollSync
        });
        cosmic::task::batch(vec![
            self.scroll_to_offset(target),
            self.refresh_loads(),
            delayed,
        ])
    }

    /// Zooms the grid by one step. The item at the top of the view stays at the
    /// top, so the view doesn't jump away from what you were looking at.
    pub(super) fn zoom(&mut self, zoom_in: bool) -> Task<Message> {
        let scaled = if zoom_in {
            self.gallery.tile * ZOOM_STEP
        } else {
            self.gallery.tile / ZOOM_STEP
        };
        let target = scaled.clamp(ZOOM_MIN, ZOOM_MAX);
        if (target - self.gallery.tile).abs() < 0.5 {
            return Task::none();
        }
        let top_item = self
            .gallery
            .layout
            .items_in(self.gallery.scroll_y, self.gallery.viewport_h)
            .start;
        self.gallery.tile = target;
        self.recompute_columns();
        self.relayout_keeping(top_item)
    }

    pub(super) fn recompute_columns(&mut self) {
        self.gallery.cols = layout::columns_for(
            self.content_width() - GALLERY_CHROME_W,
            self.gallery.tile,
            self.gallery.gap,
        );
    }

    /// Applies the gap from the settings dialog. Returns the relayout task.
    pub(super) fn apply_gap(&mut self) -> Task<Message> {
        let gap = self.settings.draft.gap;
        self.config.gap = gap;
        if f64::from(gap) == self.gallery.gap {
            return Task::none();
        }
        let top_item = self
            .gallery
            .layout
            .items_in(self.gallery.scroll_y, self.gallery.viewport_h)
            .start;
        self.gallery.gap = f64::from(gap);
        self.recompute_columns();
        self.relayout_keeping(top_item)
    }

    /// Rebuilds the layout and puts `top_item` back at the top of the view, so a
    /// change of tile size or gap doesn't jump away from what you were looking at.
    pub(super) fn relayout_keeping(&mut self, top_item: usize) -> Task<Message> {
        self.rebuild_layout();
        let target = self.gallery.layout.top_of_item(top_item).unwrap_or(0.0);
        self.restore_scroll(target)
    }

    pub(super) fn rebuild_layout(&mut self) {
        self.gallery.layout = Layout::build(
            &self.library.items,
            self.gallery.cols,
            self.gallery.tile,
            self.gallery.gap,
        );
    }

    pub(super) fn is_inflight(&self, index: usize, kind: LoadKind) -> bool {
        self.gallery.inflight.contains_key(&(index, kind))
    }

    /// Brings memory and pending loads in line with the current viewport.
    /// Called on every scroll, resize and rescan.
    pub(super) fn refresh_loads(&mut self) -> Task<Message> {
        let vh = self.gallery.viewport_h;
        let visible: Span = self.gallery.layout.items_in(self.gallery.scroll_y, vh);
        let window: Span = self
            .gallery
            .layout
            .items_in(self.gallery.scroll_y - vh, vh * 3.0);

        // Drop what left the window and cancel its loads.
        self.gallery.tiny.retain(|i, _| window.contains(*i));
        self.gallery.full.retain(|i, _| visible.contains(*i));
        self.gallery.inflight.retain(|(i, kind), load| {
            let keep = match kind {
                LoadKind::Full => visible.contains(*i),
                _ => window.contains(*i),
            };
            if !keep {
                load.cancel.store(true, Ordering::Relaxed);
            }
            keep
        });

        let mut tasks = Vec::new();
        // Visible tiles first: full resolution, plus the cached preview if there is one.
        for i in visible.iter() {
            if self.hides_index(i) {
                continue;
            }
            if !self.gallery.full.contains_key(&i)
                && !self.gallery.failed.contains(&i)
                && !self.is_inflight(i, LoadKind::Full)
            {
                tasks.push(self.spawn_job(i, LoadKind::Full, true));
            }
            if !self.gallery.tiny.contains_key(&i) && !self.is_inflight(i, LoadKind::TinyCached) {
                tasks.push(self.spawn_job(i, LoadKind::TinyCached, true));
            }
        }
        // Surrounding tiles: previews only, decoded if not cached.
        for i in window.iter() {
            if visible.contains(i) || self.hides_index(i) {
                continue;
            }
            if !self.gallery.tiny.contains_key(&i)
                && !self.gallery.failed.contains(&i)
                && !self.is_inflight(i, LoadKind::TinyDecode)
            {
                tasks.push(self.spawn_job(i, LoadKind::TinyDecode, false));
            }
        }
        cosmic::task::batch(tasks)
    }

    /// Queues one load. Its work is done by `run_load`.
    pub(super) fn spawn_job(
        &mut self,
        index: usize,
        kind: LoadKind,
        visible: bool,
    ) -> Task<Message> {
        let item = self.library.items[index].clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.gallery.next_job += 1;
        let job = self.gallery.next_job;
        self.gallery.inflight.insert(
            (index, kind),
            Inflight {
                job,
                cancel: Arc::clone(&cancel),
            },
        );
        cosmic::task::future(async move {
            let (tiny, full) = run_load(item, kind, visible, cancel).await;
            Message::TileReady {
                index,
                kind,
                job,
                tiny,
                full,
            }
        })
    }
}
