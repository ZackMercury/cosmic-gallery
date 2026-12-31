//! Central message dispatcher. Feature-specific state transitions live in
//! their substate modules; this match only routes each message.

use super::*;

impl App {
    pub(super) fn handle_message(&mut self, message: Message) -> Task<Message> {
        let _profile = crate::profile::scope(&crate::profile::UPDATE);
        match message {
            Message::OpenSettings => {
                self.settings.draft = SettingsDraft::from_config(&self.config);
                self.reload_apps();
                self.settings.open = true;
                Task::none()
            }
            Message::CloseSettings => {
                self.settings.open = false;
                Task::none()
            }
            Message::SettingsInput(text) => {
                self.settings.draft.location_input = text;
                Task::none()
            }
            Message::SettingsGap(gap) => {
                self.settings.draft.gap = gap;
                Task::none()
            }
            Message::SettingsHideDupes(on) => {
                self.settings.draft.hide_dupes = on;
                Task::none()
            }
            Message::SettingsHideCopies(on) => {
                self.settings.draft.hide_copies = on;
                Task::none()
            }
            Message::OpenCopies => {
                self.dialog = DialogState::DuplicateCopies;
                Task::none()
            }
            Message::CancelCopies => {
                self.close_copies();
                Task::none()
            }
            Message::ResolveCopies(keep) => {
                self.close_copies();
                // Settings was open behind the modal. Close it too, so it doesn't come back.
                self.settings.open = false;
                let doomed = duplicates::copies_to_remove(&self.library.copy_scan, keep);
                if doomed.is_empty() {
                    return self.push_toast("No duplicate copies to remove".to_string());
                }
                cosmic::task::future(async move {
                    let (trashed, error) =
                        tokio::task::spawn_blocking(move || clip::trash_many(&doomed))
                            .await
                            .unwrap_or_else(|_| {
                                (Vec::new(), Some("trash task failed".to_string()))
                            });
                    Message::DuplicatesTrashed { trashed, error }
                })
            }
            Message::CacheAllThumbs => {
                if self.library.thumb_progress.running.load(Ordering::Relaxed) {
                    return Task::none();
                }
                // Close Settings so the progress label in the gallery is visible.
                self.settings.open = false;
                self.library
                    .thumb_progress
                    .running
                    .store(true, Ordering::Relaxed);
                let items = self.library.all.clone();
                let progress = Arc::clone(&self.library.thumb_progress);
                cosmic::task::future(async move {
                    let _ =
                        tokio::task::spawn_blocking(move || thumbs::cache_all(&items, &progress))
                            .await;
                    Message::ThumbsCacheDone
                })
            }
            Message::ThumbTick => Task::none(),
            Message::TabActivated(entity) => {
                let Some(tab) = self.tabs.data::<Tab>(entity).copied() else {
                    return Task::none();
                };
                if tab == self.active_tab {
                    return Task::none();
                }
                if tab == Tab::Censored {
                    if self.config.pin.is_none() {
                        return self.push_toast(
                            "Set a PIN in Settings to open the Private tab".to_string(),
                        );
                    }
                    // Asked for each visit. The tab only changes after the PIN is accepted.
                    return self.open_pin_dialog(pin::Step::Unlock(pin::Unlock::Tab));
                }
                self.show_tab(tab)
            }
            Message::MapTick => Task::none(),
            Message::MapReady(result) => {
                if self.active_tab == Tab::Map {
                    match result {
                        Ok(data) => {
                            let count = data.points.len();
                            self.map.state = MapState::Ready {
                                points: Arc::new(data.points),
                                count,
                            };
                        }
                        Err(reason) => self.map.state = MapState::Failed(reason),
                    }
                }
                Task::none()
            }
            Message::MapView { view, size } => {
                // Keep tiles near the current zoom; drop the rest so memory stays bounded.
                let near = |z: u32| (i64::from(z) - i64::from(view.zoom)).abs() <= 4;
                self.map.tiles.retain(|(z, _, _), _| near(*z));
                self.map.pending.retain(|(z, _, _)| near(*z));
                let mut tasks: Vec<Task<Message>> = Vec::new();
                for t in map::tiles_at(view, size.0, size.1, map::tile_level(view.zoom)) {
                    let key = (t.zoom, t.x, t.y);
                    if self.map.tiles.contains_key(&key) || self.map.pending.contains(&key) {
                        continue;
                    }
                    self.map.pending.insert(key);
                    tasks.push(cosmic::task::future(async move {
                        let tile = tokio::task::spawn_blocking(move || {
                            map::fetch_tile(key.0, key.1 as u32, key.2 as u32)
                        })
                        .await
                        .ok()
                        .flatten();
                        Message::MapTileReady { key, tile }
                    }));
                }
                cosmic::task::batch(tasks)
            }
            Message::MapTileReady { key, tile } => {
                self.map.pending.remove(&key);
                if let Some(tile) = tile {
                    self.map
                        .tiles
                        .insert(key, Handle::from_rgba(tile.width, tile.height, tile.rgba));
                }
                Task::none()
            }
            Message::MapOpen(index) => match &self.map.state {
                MapState::Ready { points, .. } => match points.get(index) {
                    Some(point) if point.is_video => {
                        cosmic::task::message(Message::OpenVideo(point.path.clone()))
                    }
                    Some(point) => cosmic::task::message(Message::OpenImage(point.path.clone())),
                    None => Task::none(),
                },
                _ => Task::none(),
            },
            Message::UncachedTick => {
                if !self.library.uncached_dirty {
                    return Task::none();
                }
                self.library.uncached_dirty = false;
                self.refresh_uncached()
            }
            Message::ThumbsCacheDone => {
                self.library
                    .thumb_progress
                    .running
                    .store(false, Ordering::Relaxed);
                self.refresh_uncached()
            }
            Message::UncachedCounted(status) => {
                self.library.uncached = status.missing;
                self.library.thumb_failed = status.failed;
                Task::none()
            }
            Message::CopiesFound(scan) => {
                // Only a change to the hidden set needs a grid rebuild. Most scans
                // (after a delete, for example) change nothing visible.
                let next = if self.config.hide_duplicate_copies {
                    duplicates::hidden_copies(&scan)
                } else {
                    HashSet::new()
                };
                let changed = next != self.library.hidden_copies;
                self.library.copy_scan = scan;
                if changed {
                    self.refresh_items()
                } else {
                    Task::none()
                }
            }
            Message::OpenDuplicates => {
                self.dialog = DialogState::DuplicatePairs(self.library.duplicate_count);
                Task::none()
            }
            Message::CancelDuplicates => {
                self.close_dupes();
                Task::none()
            }
            Message::ResolveDuplicates(keep) => {
                self.close_dupes();
                // Settings was open behind the modal. Close it too, so it doesn't come back.
                self.settings.open = false;
                let doomed = duplicates::to_delete(&duplicates::pairs(&self.library.all), keep);
                if doomed.is_empty() {
                    return self.push_toast("No duplicates to remove".to_string());
                }
                cosmic::task::future(async move {
                    let (trashed, error) =
                        tokio::task::spawn_blocking(move || clip::trash_many(&doomed))
                            .await
                            .unwrap_or_else(|_| {
                                (Vec::new(), Some("trash task failed".to_string()))
                            });
                    Message::DuplicatesTrashed { trashed, error }
                })
            }
            Message::DuplicatesTrashed { trashed, error } => {
                let gone: HashSet<PathBuf> = trashed.into_iter().collect();
                self.library.all.retain(|item| !gone.contains(&item.path));
                let text = match error {
                    Some(error) => format!("Moved {} duplicates to Trash; {error}", gone.len()),
                    None => format!("Moved {} duplicates to Trash", gone.len()),
                };
                let toast = self.push_toast(text);
                cosmic::task::batch(vec![
                    toast,
                    self.refresh_items(),
                    self.refresh_copies(),
                    self.refresh_uncached(),
                ])
            }
            Message::AddTypedLocation => {
                let typed = PathBuf::from(self.settings.draft.location_input.trim());
                self.settings.draft.location_input.clear();
                self.add_draft_location(typed);
                Task::none()
            }
            Message::PickFolder => {
                let dialog =
                    cosmic::dialog::file_chooser::open::Dialog::new().title("Choose media folder");
                cosmic::task::future(async move {
                    match dialog.open_folder().await {
                        Ok(response) => Message::LocationPicked(
                            response.url().to_file_path().unwrap_or_default(),
                        ),
                        Err(_) => Message::PickCancelled,
                    }
                })
            }
            Message::PickCancelled => Task::none(),
            Message::LocationPicked(path) => {
                self.add_draft_location(path);
                Task::none()
            }
            Message::RemoveLocation(index) => {
                if index < self.settings.draft.locations.len() {
                    self.settings.draft.locations.remove(index);
                }
                Task::none()
            }
            Message::SaveSettings => {
                if self.settings.draft.locations.is_empty() {
                    return Task::none();
                }
                self.config.media_locations = self.settings.draft.locations.clone();
                self.config.hide_iphone_dupes = self.settings.draft.hide_dupes;
                self.config.hide_duplicate_copies = self.settings.draft.hide_copies;
                self.config.excluded_locations = self.settings.draft.excluded.clone();
                self.config.photo_app = self.settings.draft.photo_app.clone();
                let old_engine = self.config.search_engine;
                self.config.search_engine = self.settings.draft.search_engine;
                self.config.video_label_mode = self.settings.draft.video_label_mode;
                self.config.video_sample_secs = self.settings.draft.video_sample_secs;
                self.config.video_max_frames = self.settings.draft.video_max_frames;
                if old_engine != self.config.search_engine
                    && labeling::is_active(self.labeling.label.state())
                {
                    self.labeling.label.request_stop();
                    self.config.label_state = LabelRunState::Stopped;
                }
                let theme_changed = self.config.theme != self.settings.draft.theme;
                self.config.theme = self.settings.draft.theme;
                let theme = if theme_changed {
                    cosmic::command::set_theme(theme_for(self.config.theme))
                } else {
                    Task::none()
                };
                let relayout = self.apply_gap();
                config::save(&self.config);
                self.settings.open = false;
                let sidebar = self.set_sidebar_open(self.search.open);
                cosmic::task::batch(vec![relayout, theme, sidebar, self.scan()])
            }
            Message::ToggleSearchSidebar => {
                if !self.search_available() {
                    return Task::none();
                }
                let open = !self.search.open;
                self.set_sidebar_open(open)
            }
            Message::CloseSearchSidebar => self.set_sidebar_open(false),
            Message::SearchQuery(text) => {
                self.search.query = text;
                if self.active_tab == Tab::Map {
                    if self.search.query.trim().is_empty() {
                        return Task::none();
                    }
                    return self.show_tab(Tab::Recents);
                }
                self.refresh_items()
            }
            Message::AltChanged(held) => {
                self.gallery.alt_held = held;
                Task::none()
            }
            Message::SettingsSearchEngine(index) => {
                if let Some(engine) = settings::SEARCH_ENGINES.get(index) {
                    self.settings.draft.search_engine = *engine;
                }
                Task::none()
            }
            Message::SettingsVideoMode(index) => {
                if let Some(mode) = settings::VIDEO_MODES.get(index) {
                    self.settings.draft.video_label_mode = *mode;
                }
                Task::none()
            }
            Message::SettingsVideoSecs(value) => {
                self.settings.draft.video_sample_secs = value.max(1);
                Task::none()
            }
            Message::SettingsVideoMaxFrames(value) => {
                self.settings.draft.video_max_frames = value.max(1);
                Task::none()
            }
            Message::InstallEngine(engine) => {
                if engine == SearchEngine::None || self.labeling.install_engine.is_some() {
                    return Task::none();
                }
                self.config.search_engine = engine;
                config::save(&self.config);
                self.labeling.install = Arc::new(labeling::InstallControl::default());
                self.labeling.install_engine = Some(engine);
                let ctrl = Arc::clone(&self.labeling.install);
                cosmic::task::future(async move {
                    let result =
                        tokio::task::spawn_blocking(move || labeling::install(engine, &ctrl))
                            .await
                            .unwrap_or_else(|_| Err("install task failed".to_string()));
                    Message::InstallDone { engine, result }
                })
            }
            Message::InstallDone { engine, result } => {
                if self.labeling.install_engine == Some(engine) {
                    self.labeling.install_engine = None;
                }
                match result {
                    Ok(()) => {
                        self.push_toast(format!("{} installed", labeling::engine_label(engine)))
                    }
                    Err(error) => self.push_toast(format!("Install failed: {error}")),
                }
            }
            Message::LabelMedia => {
                let engine = self.settings.draft.search_engine;
                if engine == SearchEngine::None {
                    return Task::none();
                }
                if !labeling::installed(engine) {
                    return self.push_toast("Install the search engine first".to_string());
                }
                if self.config.search_engine != engine {
                    self.config.search_engine = engine;
                    config::save(&self.config);
                }
                if labeling::is_active(self.labeling.label.state())
                    || self.labeling.label.alive.load(Ordering::Relaxed)
                {
                    return Task::none();
                }
                self.start_label_worker(engine)
            }
            Message::PauseLabeling => {
                if self.labeling.label.state() == LabelRunState::Running {
                    self.labeling.label.set_state(LabelRunState::Paused);
                    self.config.label_state = LabelRunState::Paused;
                    config::save(&self.config);
                }
                Task::none()
            }
            Message::ResumeLabeling => {
                let engine = self.config.search_engine;
                if engine == SearchEngine::None || !labeling::installed(engine) {
                    return self.push_toast("Install the search engine first".to_string());
                }
                if self.labeling.label.state() == LabelRunState::Paused
                    && self.labeling.label.alive.load(Ordering::Relaxed)
                {
                    self.labeling.label.set_state(LabelRunState::Running);
                    self.config.label_state = LabelRunState::Running;
                    config::save(&self.config);
                    Task::none()
                } else {
                    self.start_label_worker(engine)
                }
            }
            Message::StopLabeling => {
                if labeling::is_active(self.labeling.label.state())
                    || self.labeling.label.alive.load(Ordering::Relaxed)
                {
                    self.labeling.label.request_stop();
                    self.config.label_state = LabelRunState::Stopped;
                    config::save(&self.config);
                }
                Task::none()
            }
            Message::ClearLabels => {
                let engine = self.settings.draft.search_engine;
                if engine == SearchEngine::None {
                    return Task::none();
                }
                self.stop_active_label_job();
                let removed = match labeling::clear_labels(engine) {
                    Ok(removed) => removed,
                    Err(error) => {
                        return self.push_toast(format!("Could not clear labels: {error}"))
                    }
                };
                self.reset_search_label_cache();
                let refresh = self.refresh_items();
                let toast = self.push_toast(format!(
                    "Cleared {removed} labels for {}",
                    labeling::engine_label(engine)
                ));
                cosmic::task::batch(vec![refresh, toast])
            }
            Message::RelabelAll => {
                let engine = self.settings.draft.search_engine;
                if engine == SearchEngine::None {
                    return Task::none();
                }
                if !labeling::installed(engine) {
                    return self.push_toast("Install the search engine first".to_string());
                }
                if self.config.search_engine != engine {
                    self.config.search_engine = engine;
                    config::save(&self.config);
                }
                let was_alive = self.labeling.label.alive.load(Ordering::Relaxed)
                    || labeling::is_active(self.labeling.label.state());
                self.stop_active_label_job();
                if let Err(error) = labeling::clear_labels(engine) {
                    return self.push_toast(format!("Could not clear labels: {error}"));
                }
                self.reset_search_label_cache();
                let refresh = self.refresh_items();
                if was_alive {
                    // Wait for the old runtime to shut down before starting a
                    // fresh one, so two models don't compete for VRAM.
                    self.labeling.pending_engine = Some(engine);
                    refresh
                } else {
                    let start = self.start_label_worker(engine);
                    cosmic::task::batch(vec![refresh, start])
                }
            }
            Message::LabelWorkerExited(id) => {
                if id == self.labeling.label.id {
                    let task = self.sync_label_state();
                    if let Some(engine) = self.labeling.pending_engine.take() {
                        let start = self.start_label_worker(engine);
                        return cosmic::task::batch(vec![task, start]);
                    }
                    task
                } else {
                    Task::none()
                }
            }
            Message::JobTick => {
                // Pick up labels appended by an ongoing labeling run.
                self.refresh_search_labels();
                self.sync_label_state()
            }
            Message::SettingsPhotoApp(index) => {
                if let Some(app) = self.photo_apps.get(index) {
                    self.settings.draft.photo_app = Some(app.id.clone());
                }
                Task::none()
            }
            Message::PickPhotoApp(index) => {
                let Some(app) = self.photo_apps.get(index).cloned() else {
                    return Task::none();
                };
                self.use_photo_app(app)
            }
            Message::CancelPhotoPicker => {
                self.close_app_picker();
                Task::none()
            }
            Message::PhotoPickerChooseApp => choose_program(Message::PhotoPickerAppChosen),
            Message::PhotoPickerAppChosen(Some(path)) => match self.remember_app(&path) {
                Ok(app) => self.use_photo_app(app),
                Err(error) => self.push_toast(error),
            },
            Message::PhotoPickerAppChosen(None) => Task::none(),
            Message::SettingsChooseApp => choose_program(Message::SettingsAppChosen),
            Message::SettingsAppChosen(Some(path)) => match self.remember_app(&path) {
                Ok(app) => {
                    self.settings.draft.photo_app = Some(app.id);
                    Task::none()
                }
                Err(error) => self.push_toast(error),
            },
            Message::SettingsAppChosen(None) => Task::none(),
            Message::SettingsTheme(index) => {
                if let Some(theme) = settings::THEMES.get(index) {
                    self.settings.draft.theme = *theme;
                }
                Task::none()
            }
            Message::ExcludedInput(text) => {
                self.settings.draft.excluded_input = text;
                Task::none()
            }
            Message::AddTypedExcluded => {
                let typed = PathBuf::from(self.settings.draft.excluded_input.trim());
                self.settings.draft.excluded_input.clear();
                self.add_draft_excluded(typed);
                Task::none()
            }
            Message::PickExcluded => {
                let dialog = cosmic::dialog::file_chooser::open::Dialog::new()
                    .title("Choose folder to exclude");
                cosmic::task::future(async move {
                    match dialog.open_folder().await {
                        Ok(response) => Message::ExcludedPicked(
                            response.url().to_file_path().unwrap_or_default(),
                        ),
                        Err(_) => Message::PickCancelled,
                    }
                })
            }
            Message::ExcludedPicked(path) => {
                self.add_draft_excluded(path);
                Task::none()
            }
            Message::RemoveExcluded(index) => {
                if index < self.settings.draft.excluded.len() {
                    self.settings.draft.excluded.remove(index);
                }
                Task::none()
            }
            Message::SetStartup(position) => {
                self.config.startup = position;
                config::save(&self.config);
                Task::none()
            }
            Message::StartupScroll => {
                if self.config.startup.at_top(self.config.sort) {
                    return Task::none();
                }
                let y = (self.gallery.layout.total() - self.gallery.viewport_h).max(0.0);
                self.restore_scroll(y)
            }
            Message::OpenPinSetup => {
                let step = if self.config.pin.is_some() {
                    pin::Step::ChangeVerify
                } else {
                    pin::Step::SetNew
                };
                self.open_pin_dialog(step)
            }
            Message::PinInput(text) => {
                if let Some(d) = self.dialog.pin_mut() {
                    d.entry = pin::digits_only(&text);
                }
                Task::none()
            }
            Message::PinInputConfirm(text) => {
                if let Some(d) = self.dialog.pin_mut() {
                    d.confirm = pin::digits_only(&text);
                }
                Task::none()
            }
            Message::PinSubmit => self.submit_pin(),
            Message::PinCancel => {
                self.close_pin();
                Task::none()
            }
            Message::ToggleFavourite(index) => self.toggle_favourite(index),
            Message::CensorItem(index) => self.censor(index),
            Message::AskUncensor(index) => {
                let close = self.close_menu();
                let task = match self.library.items.get(index) {
                    Some(item) => {
                        let path = item.path.clone();
                        self.open_pin_dialog(pin::Step::Unlock(pin::Unlock::Uncensor(path)))
                    }
                    None => Task::none(),
                };
                cosmic::task::batch(vec![close, task])
            }
            Message::BlurReady(list) => {
                for (path, handle) in list {
                    self.blurred.insert(path, handle);
                }
                Task::none()
            }
            Message::CopyAsFile(index) if self.hides_index(index) => {
                self.ask_copy_unlock(index, false)
            }
            Message::CopyForChat(index) if self.hides_index(index) => {
                self.ask_copy_unlock(index, true)
            }
            Message::ItemClicked(index) if self.menu_popup.is_none() && self.hides_index(index) => {
                match self.library.items.get(index) {
                    Some(item) => {
                        let path = item.path.clone();
                        self.open_pin_dialog(pin::Step::Unlock(pin::Unlock::Open(path)))
                    }
                    None => Task::none(),
                }
            }
            Message::SetSort(order) => {
                if self.config.sort == order {
                    return Task::none();
                }
                self.config.sort = order;
                config::save(&self.config);
                self.refresh_items()
            }
            Message::Rescan => {
                self.settings.open = false;
                self.scan()
            }
            Message::Scanned(items) => {
                self.scanning = false;
                self.library.all = items;
                let censored: Vec<MediaItem> = self
                    .library
                    .all
                    .iter()
                    .filter(|item| self.is_censored(&item.path))
                    .cloned()
                    .collect();
                let mut tasks = vec![
                    self.refresh_items(),
                    self.refresh_copies(),
                    self.refresh_uncached(),
                ];
                if !censored.is_empty() {
                    tasks.push(Self::blur_task(censored));
                }
                let mut done = cosmic::task::batch(tasks);
                if std::mem::take(&mut self.gallery.startup_pending) {
                    done = done.chain(cosmic::task::message(Message::StartupScroll));
                }
                let auto_resume = std::mem::take(&mut self.labeling.auto_resume);
                if auto_resume
                    && matches!(
                        self.config.label_state,
                        LabelRunState::Running | LabelRunState::Paused
                    )
                {
                    let engine = self.config.search_engine;
                    if labeling::installed(engine) {
                        let start = self.start_label_worker(engine);
                        done = done.chain(start);
                    } else {
                        self.config.label_state = LabelRunState::Stopped;
                        config::save(&self.config);
                        let toast = self.push_toast(
                            "Search engine is not installed. Labeling did not resume.".to_string(),
                        );
                        done = done.chain(toast);
                    }
                }
                done
            }
            Message::ScanError(_msg) => {
                self.scanning = false;
                Task::none()
            }
            Message::ScanTick => Task::none(),
            Message::WindowResized(width, height) => {
                self.gallery.viewport_h = (f64::from(height) - HEADER_CHROME_H).max(1.0);
                self.gallery.window_w = f64::from(width);
                let cols = layout::columns_for(
                    self.content_width() - GALLERY_CHROME_W,
                    self.gallery.tile,
                    self.gallery.gap,
                );
                if cols != self.gallery.cols {
                    self.gallery.cols = cols;
                    self.rebuild_layout();
                }
                self.refresh_loads()
            }
            Message::Scrolled { y, height } => {
                let y = f64::from(y).max(0.0);
                if height > 0.0 {
                    self.gallery.viewport_h = f64::from(height);
                }
                if let Some(target) = self.gallery.scroll_restore {
                    // A fresh scrollable reports 0 before our restore lands;
                    // ignore that so it cannot overwrite the saved position.
                    if target > 0.5 && y < 0.5 {
                        return Task::none();
                    }
                    if (y - target).abs() <= 1.0 || y > 0.5 {
                        // Restore confirmed, or the user scrolled by hand.
                        self.gallery.scroll_restore = None;
                    }
                }
                self.gallery.scroll_y = y;
                self.refresh_loads()
            }
            Message::ScrollSync => match self.gallery.scroll_restore {
                Some(target) => {
                    self.gallery.scroll_y = target;
                    self.scroll_to_offset(target)
                }
                None => Task::none(),
            },
            Message::TileReady {
                index,
                kind,
                job,
                tiny,
                full,
            } => {
                // Only the load currently registered for this tile may apply its
                // result. A cancelled load's late result must not remove the live
                // entry or mark the tile failed.
                if self.gallery.inflight.get(&(index, kind)).map(|inf| inf.job) != Some(job) {
                    return Task::none();
                }
                self.gallery.inflight.remove(&(index, kind));
                let nothing = tiny.is_none() && full.is_none();
                // A decode wrote (or failed to write) a preview, so the thumbnail count is stale.
                if matches!(kind, LoadKind::TinyDecode | LoadKind::Full) {
                    self.library.uncached_dirty = true;
                    // Undecodable: record it on disk, so it stops counting as uncached.
                    if nothing {
                        if let Some(item) = self.library.items.get(index) {
                            crate::cache::mark_failed(&item.path, item.mtime, item.size);
                        }
                    }
                }
                if let Some(tiny) = tiny {
                    self.gallery
                        .tiny
                        .entry(index)
                        .or_insert_with(|| to_handle(tiny));
                }
                if let Some(full) = full {
                    self.gallery.full.insert(index, to_handle(full));
                }
                // A cache miss is expected for `TinyCached`; any other empty result is a failure.
                if nothing && kind != LoadKind::TinyCached {
                    self.gallery.failed.insert(index);
                }
                Task::none()
            }
            Message::ItemClicked(_) if self.menu_popup.is_some() => self.close_menu(),
            Message::DismissMenu => self.close_menu(),
            Message::Zoom(zoom_in) => self.zoom(zoom_in),
            Message::TileHover(index) => {
                self.selection.hovered = Some(index);
                if self.selection.select_mode {
                    // Hovering a tile with the left button held applies the stroke:
                    // dragging selects, or deselects when the stroke started on
                    // a checked tile.
                    if LEFT_DOWN.load(Ordering::Relaxed) {
                        if let Some(selects) = self.selection.stroke {
                            self.set_selected(index, selects);
                        }
                    }
                } else if self
                    .selection
                    .press
                    .is_some_and(|press| press.index != index)
                {
                    // The pointer moved to another tile while held: not a click or a long press.
                    self.selection.press = None;
                }
                Task::none()
            }
            Message::TileUnhover(index) => {
                if self.selection.hovered == Some(index) {
                    self.selection.hovered = None;
                    if !self.selection.select_mode
                        && self
                            .selection
                            .press
                            .is_some_and(|press| press.index == index)
                    {
                        self.selection.press = None;
                    }
                }
                Task::none()
            }
            Message::TilePressed(index) => {
                if self.menu_popup.is_some() {
                    return self.close_menu();
                }
                if self.selection.select_mode {
                    // The pressed tile sets the stroke: pressing an unchecked tile
                    // checks it and starts selecting, a checked one unchecks it and
                    // starts deselecting.
                    let selects = !self.selection.selected.contains(&index);
                    self.selection.stroke = Some(selects);
                    self.set_selected(index, selects);
                    return Task::none();
                }
                self.selection.next_press += 1;
                let seq = self.selection.next_press;
                self.selection.press = Some(Press { index, seq });
                cosmic::task::future(async move {
                    tokio::time::sleep(LONG_PRESS).await;
                    Message::LongPress(seq)
                })
            }
            Message::TileReleased(index) => {
                if self.selection.select_mode {
                    // The stroke ends. A release outside the tiles leaves a stale
                    // stroke behind, but the next press replaces it and hover only
                    // applies while the button is down.
                    self.selection.stroke = None;
                    return Task::none();
                }
                match self.selection.press.take() {
                    Some(press) if press.index == index => {
                        self.handle_message(Message::ItemClicked(index))
                    }
                    _ => Task::none(),
                }
            }
            Message::LongPress(seq) => {
                let Some(press) = self.selection.press else {
                    return Task::none();
                };
                if press.seq != seq
                    || self.selection.hovered != Some(press.index)
                    || !LEFT_DOWN.load(Ordering::Relaxed)
                {
                    return Task::none();
                }
                self.selection.press = None;
                self.begin_select_mode(press.index);
                Task::none()
            }
            Message::ToggleSelect(index) => {
                self.toggle_selected(index);
                // Toggling the checkbox itself is not a tile stroke.
                self.selection.stroke = None;
                Task::none()
            }
            Message::ExitSelectMode => {
                self.exit_select_mode();
                Task::none()
            }
            Message::OpenTimestampDialog => {
                let first = self
                    .selection
                    .selected
                    .iter()
                    .min()
                    .and_then(|index| self.library.items.get(*index))
                    .map(|item| item.wall);
                let Some(wall) = first else {
                    return Task::none();
                };
                self.set_timestamp(ui::timestamp::Dialog::from_wall(
                    wall,
                    self.selection.selected.len(),
                ));
                Task::none()
            }
            Message::AskDeleteSelected => {
                if self.selection.selected.is_empty() {
                    return Task::none();
                }
                self.dialog = DialogState::DeleteSelected;
                Task::none()
            }
            Message::ConfirmDeleteSelected => {
                self.close_delete_selected();
                let paths = self.selected_paths();
                if paths.is_empty() {
                    return Task::none();
                }
                cosmic::task::future(async move {
                    let (trashed, error) =
                        tokio::task::spawn_blocking(move || clip::trash_many(&paths))
                            .await
                            .unwrap_or_else(|_| {
                                (Vec::new(), Some("delete task failed".to_string()))
                            });
                    Message::SelectedTrashed { trashed, error }
                })
            }
            Message::SelectedTrashed { trashed, error } => {
                let count = trashed.len();
                for path in &trashed {
                    self.undo_stack.push(path.clone());
                    if self.undo_stack.len() > UNDO_LIMIT {
                        self.undo_stack.remove(0);
                    }
                }
                self.library
                    .all
                    .retain(|item| !trashed.contains(&item.path));
                self.exit_select_mode();
                let toast = if count > 0 {
                    let text = if count == 1 {
                        "Moved to Trash".to_string()
                    } else {
                        format!("Moved {count} files to Trash")
                    };
                    Some(self.push_toast(text))
                } else {
                    None
                };
                let error = error.map(|error| self.push_toast(format!("Delete failed: {error}")));
                let mut tasks = vec![
                    self.refresh_items(),
                    self.refresh_copies(),
                    self.refresh_uncached(),
                ];
                tasks.extend(toast);
                tasks.extend(error);
                cosmic::task::batch(tasks)
            }
            Message::TimestampDate(date) => {
                if let Some(d) = self.dialog.timestamp_mut() {
                    d.model.selected = date;
                    d.day_selected = true;
                    d.error = None;
                }
                Task::none()
            }
            Message::TimestampPrevMonth => {
                if let Some(d) = self.dialog.timestamp_mut() {
                    d.prev_month();
                }
                Task::none()
            }
            Message::TimestampNextMonth => {
                if let Some(d) = self.dialog.timestamp_mut() {
                    d.next_month();
                }
                Task::none()
            }
            Message::TimestampTime(text) => {
                if let Some(d) = self.dialog.timestamp_mut() {
                    d.time = text;
                    d.error = None;
                }
                Task::none()
            }
            Message::TimestampApply => {
                let Some(d) = self.dialog.timestamp() else {
                    return Task::none();
                };
                if !d.day_selected {
                    return Task::none();
                }
                let Some((hour, minute)) = ui::timestamp::parse_time(&d.time) else {
                    if let Some(d) = self.dialog.timestamp_mut() {
                        d.error = Some("Enter the time as HH:MM.".to_string());
                    }
                    return Task::none();
                };
                let date = d.model.selected;
                let wall = calendar::wall_from_parts(
                    i64::from(date.year()),
                    date.month() as u32,
                    date.day() as u32,
                    hour,
                    minute,
                    0,
                );
                let paths = self.selected_paths();
                if paths.is_empty() {
                    self.close_timestamp();
                    return Task::none();
                }
                cosmic::task::future(async move {
                    let (items, error) =
                        tokio::task::spawn_blocking(move || stamp_items(&paths, wall))
                            .await
                            .unwrap_or_else(|_| {
                                (Vec::new(), Some("timestamp task failed".to_string()))
                            });
                    Message::TimestampsApplied { items, error }
                })
            }
            Message::TimestampCancel => {
                self.close_timestamp();
                Task::none()
            }
            Message::TimestampsApplied { items, error } => {
                self.close_timestamp();
                self.exit_select_mode();
                for item in items {
                    match self
                        .library
                        .all
                        .iter_mut()
                        .find(|existing| existing.path == item.path)
                    {
                        Some(slot) => *slot = item,
                        None => self.library.all.push(item),
                    }
                }
                let toast = match &error {
                    Some(error) => self.push_toast(format!("Timestamp: {error}")),
                    None => self.push_toast("Timestamp changed".to_string()),
                };
                self.reset_search_label_cache();
                cosmic::task::batch(vec![
                    toast,
                    self.refresh_items(),
                    self.refresh_copies(),
                    self.refresh_uncached(),
                ])
            }
            Message::DeleteKey => {
                if self.settings.open
                    || self.dialog.duplicate_pairs().is_some()
                    || self.dialog.copies_open()
                    || self.dialog.pin().is_some()
                    || self.dialog.app_picker().is_some()
                    || self.dialog.timestamp().is_some()
                    || self.dialog.delete_selected()
                {
                    return Task::none();
                }
                if self.selection.select_mode {
                    if self.selection.selected.is_empty() {
                        self.exit_select_mode();
                        return Task::none();
                    }
                    return self.handle_message(Message::AskDeleteSelected);
                }
                match self.selection.hovered {
                    Some(index) => self.handle_message(Message::AskDelete(index)),
                    None => Task::none(),
                }
            }
            Message::ItemClicked(index) => match self.library.items.get(index) {
                Some(item) if item.is_video => {
                    cosmic::task::message(Message::OpenVideo(item.path.clone()))
                }
                Some(item) => cosmic::task::message(Message::OpenImage(item.path.clone())),
                None => Task::none(),
            },
            Message::OpenMenu(index) => self.open_menu(index),
            Message::OpenWith(index) => {
                let close = self.close_menu();
                let Some(item) = self.library.items.get(index).cloned() else {
                    return close;
                };
                if self.hides_index(index) {
                    // A private file needs the PIN before an app can be chosen for it.
                    let task =
                        self.open_pin_dialog(pin::Step::Unlock(pin::Unlock::OpenWith(item.path)));
                    return cosmic::task::batch(vec![close, task]);
                }
                self.set_app_picker(AppPicker::OpenWith(item.path));
                close
            }
            Message::OpenWithPick(index) => {
                let Some(AppPicker::OpenWith(path)) = self.dialog.app_picker().cloned() else {
                    return Task::none();
                };
                let list = if media::is_video(&path) {
                    &self.video_apps
                } else {
                    &self.photo_apps
                };
                let Some(app) = list.get(index).cloned() else {
                    return Task::none();
                };
                self.close_app_picker();
                self.launch_app(&app, &path)
            }
            Message::OpenWithCancel => {
                self.close_app_picker();
                Task::none()
            }
            Message::OpenWithChooseApp => choose_program(Message::OpenWithAppChosen),
            Message::OpenWithAppChosen(Some(path)) => {
                let app = match self.remember_app(&path) {
                    Ok(app) => app,
                    Err(error) => return self.push_toast(error),
                };
                let Some(AppPicker::OpenWith(file)) = self.take_app_picker() else {
                    return Task::none();
                };
                self.launch_app(&app, &file)
            }
            Message::OpenWithAppChosen(None) => Task::none(),
            Message::ShowInFolder(index) => {
                let close = self.close_menu();
                let Some(path) = self.library.items.get(index).map(|item| item.path.clone()) else {
                    return close;
                };
                let show = cosmic::task::future(async move {
                    Message::ShowInFolderFinished(show_in_folder(&path).await)
                });
                cosmic::task::batch(vec![close, show])
            }
            Message::ShowInFolderFinished(Ok(())) => Task::none(),
            Message::ShowInFolderFinished(Err(error)) => {
                self.push_toast(format!("Could not open the folder: {error}"))
            }
            Message::MenuClosed(id) => {
                if self.menu_popup == Some(id) {
                    self.menu_popup = None;
                }
                Task::none()
            }
            Message::PointerPressed(window) => {
                if self.menu_popup.is_some_and(|id| id != window) {
                    self.close_menu()
                } else {
                    Task::none()
                }
            }
            Message::EscapePressed => {
                if self.menu_popup.is_some() {
                    return self.close_menu();
                }
                if self.dialog.timestamp().is_some() {
                    self.close_timestamp();
                    return Task::none();
                }
                if self.dialog.delete_selected() {
                    self.close_delete_selected();
                    return Task::none();
                }
                if self.dialog.delete_one().is_some() {
                    self.close_delete_one();
                    return Task::none();
                }
                if self.selection.select_mode {
                    self.exit_select_mode();
                }
                Task::none()
            }
            Message::EnterPressed => {
                if self.dialog.delete_one().is_some() {
                    self.handle_message(Message::ConfirmDelete)
                } else if self.dialog.delete_selected() {
                    self.handle_message(Message::ConfirmDeleteSelected)
                } else {
                    Task::none()
                }
            }
            Message::CopyAsFile(index) => {
                let close = self.close_menu();
                cosmic::task::batch(vec![close, self.start_copy(index, false)])
            }
            Message::CopyForChat(index) => {
                let close = self.close_menu();
                cosmic::task::batch(vec![close, self.start_copy(index, true)])
            }
            Message::CopyFinished(result) => match result {
                Ok(clip) => {
                    let toast = self.push_toast(format!("Copied: {}", clip.label));
                    cosmic::task::batch(vec![
                        iced::clipboard::write_data(clip).map(cosmic::Action::App),
                        toast,
                    ])
                }
                Err(error) => self.push_toast(format!("Copy failed: {error}")),
            },
            Message::AskDelete(index) => {
                let close = self.close_menu();
                self.set_delete_one(index);
                close
            }
            Message::CancelDelete => {
                self.close_delete_one();
                self.close_delete_selected();
                Task::none()
            }
            Message::ConfirmDelete => {
                let Some(path) = self
                    .dialog
                    .take_delete_one()
                    .and_then(|i| self.library.items.get(i))
                    .map(|item| item.path.clone())
                else {
                    return Task::none();
                };
                cosmic::task::future(async move {
                    let result =
                        tokio::task::spawn_blocking(move || clip::trash(&path).map(|()| path))
                            .await
                            .unwrap_or_else(|_| Err("delete task failed".to_string()));
                    Message::Deleted(result)
                })
            }
            Message::Deleted(Ok(path)) => {
                self.undo_stack.push(path.clone());
                if self.undo_stack.len() > UNDO_LIMIT {
                    self.undo_stack.remove(0);
                }
                self.library.all.retain(|item| item.path != path);
                let toast = self.push_toast("Moved to Trash".to_string());
                let remove = match self.library.items.iter().position(|item| item.path == path) {
                    Some(index) => self.remove_item(index),
                    None => Task::none(),
                };
                cosmic::task::batch(vec![
                    toast,
                    remove,
                    self.refresh_copies(),
                    self.refresh_uncached(),
                ])
            }
            Message::Deleted(Err(error)) => self.push_toast(format!("Delete failed: {error}")),
            Message::UndoDelete => {
                // Ignored while a dialog or Settings is open, so Ctrl+Z can't act behind them.
                if self.settings.open
                    || self.dialog.copies_open()
                    || self.dialog.duplicate_pairs().is_some()
                    || self.dialog.delete_one().is_some()
                    || self.dialog.delete_selected()
                    || self.dialog.pin().is_some()
                    || self.dialog.app_picker().is_some()
                    || self.dialog.timestamp().is_some()
                    || self.selection.select_mode
                {
                    return Task::none();
                }
                let Some(path) = self.undo_stack.pop() else {
                    return self.push_toast("Nothing to undo".to_string());
                };
                cosmic::task::future(async move {
                    let target = path.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        clip::restore_from_trash(&target)?;
                        media::item_for(&target)
                            .ok_or_else(|| "restored file is not readable".to_string())
                    })
                    .await
                    .unwrap_or_else(|_| Err("undo task failed".to_string()));
                    Message::Restored(result)
                })
            }
            Message::Restored(Ok(item)) => {
                let toast = self.push_toast("Restored from Trash".to_string());
                self.library.all.push(item);
                self.library.all.sort_by(|a, b| a.path.cmp(&b.path));
                cosmic::task::batch(vec![
                    toast,
                    self.refresh_items(),
                    self.refresh_copies(),
                    self.refresh_uncached(),
                ])
            }
            Message::Restored(Err(error)) => self.push_toast(format!("Undo failed: {error}")),
            Message::CloseToast(id) => {
                self.toasts.remove(id);
                Task::none()
            }
            Message::OpenVideo(path) => {
                // mpv, with the gallery's flags: software decode (the NVDEC path
                // corrupts some HEVC frames with colour streaks that flicker), a
                // maximized window, and Esc to close. Without mpv, use the
                // desktop's app.
                if crate::tools::available("mpv") {
                    let _ = std::process::Command::new(crate::tools::program("mpv"))
                        .args(crate::apps::mpv_args())
                        .arg(path)
                        .spawn();
                    Task::none()
                } else {
                    open_file(path)
                }
            }
            Message::OpenImage(path) => self.open_photo(path),
            Message::OpenFinished(Err(error)) => {
                self.push_toast(format!("Could not open the file: {error}"))
            }
            Message::OpenFinished(Ok(())) => Task::none(),
        }
    }
}
