//! App struct, Application impl, update, view.
//!
//! Loading works like a map that streams in around the camera:
//! - The gallery is a virtual list (`layout::Layout`). Only the rows near the
//!   scroll position exist as widgets.
//! - **Window** (one viewport above and two below the view): tiny previews
//!   are held in memory. Previews come from the disk cache or are decoded.
//! - **Viewport**: full-resolution tiles are held in memory. They are
//!   decoded on demand.
//! - Anything that leaves the window is dropped from memory, and its pending
//!   load is cancelled (the worker checks a flag before decoding).
//! - At most `GATE_PERMITS` decodes run at once, so fast scrolling can't
//!   exhaust memory or CPU.

mod gallery_ops;
mod library_ops;
mod map_ops;
mod pin_ops;
mod search_ops;
mod selection_ops;
mod state;
mod update;

pub use state::{
    DialogState, GalleryState, LabelingState, LibraryState, MapViewState, SearchState,
    SelectionState, SettingsDraft, SettingsState,
};

use crate::calendar;
use crate::clip;
use crate::config::{self, Config, LabelRunState, SearchEngine, ThemePref};
use crate::decode::{self, LoadKind, Tile};
use crate::duplicates;
use crate::geo;
use crate::labeling;
use crate::layout::{self, Layout, Span};
use crate::map;
use crate::media::{self, MediaItem, ScanProgress};
use crate::message::Message;
use crate::pin;
use crate::thumbs;
use crate::ui;
use crate::ui::context;
use crate::ui::gallery;
use crate::ui::settings;
use cosmic::app::{Core, Task};
use cosmic::cctk::wayland_protocols::xdg::shell::client::xdg_positioner::{Anchor, Gravity};
use cosmic::iced;
use cosmic::iced::runtime::platform_specific::wayland::popup::{SctkPopupSettings, SctkPositioner};
use cosmic::iced::widget::image::Handle;
use cosmic::surface::action::LiveSettings;
use cosmic::widget::toaster::{Toast, Toasts};
use cosmic::{executor, Action, ApplicationExt, Element};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Decodes running at once.
const GATE_PERMITS: usize = 4;
/// Longest one decode may run before its tile gives up and frees its permit.
const JOB_TIMEOUT: Duration = Duration::from_secs(20);
/// Window size used until the real one is reported.
const DEFAULT_WIDTH: f64 = 1200.0;
const DEFAULT_HEIGHT: f64 = 800.0;
/// Horizontal space the gallery takes outside the tile columns: padding and scrollbar.
const GALLERY_CHROME_W: f64 = 48.0;
/// Width reserved for the left search sidebar (panel plus its margins).
pub const SIDEBAR_W: f64 = 320.0;
/// Vertical space taken by the header bar.
const HEADER_CHROME_H: f64 = 60.0;
/// Tile edge limits and the factor per Ctrl+wheel step.
const ZOOM_MIN: f64 = 120.0;
const ZOOM_MAX: f64 = 480.0;
const ZOOM_STEP: f64 = 1.1;

/// Shared decode gate (async, so queued loads hold no blocking thread).
fn gate() -> &'static tokio::sync::Semaphore {
    static GATE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Semaphore::new(GATE_PERMITS))
}

/// A queued or running load. `job` tells the current load apart from a
/// cancelled one whose result is still on its way.
pub(super) struct Inflight {
    job: u64,
    cancel: Arc<AtomicBool>,
}

/// Visible loads that are pending (queued or running). Off-screen loads wait
/// until this is zero.
static VISIBLE_PENDING: OnceLock<tokio::sync::watch::Sender<usize>> = OnceLock::new();

fn visible_pending() -> &'static tokio::sync::watch::Sender<usize> {
    VISIBLE_PENDING.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// Counts one pending visible load for as long as it lives.
struct VisibleGuard;

impl VisibleGuard {
    fn new() -> Self {
        visible_pending().send_modify(|n| *n += 1);
        VisibleGuard
    }
}

impl Drop for VisibleGuard {
    fn drop(&mut self) {
        visible_pending().send_modify(|n| *n -= 1);
    }
}

/// Header tabs. Recents is the library grid; Favourites is the starred subset;
/// Censored needs the PIN; Map is the photo map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Recents,
    Favourites,
    Censored,
    Map,
}

/// The app picker dialog that is open, if any. Only one dialog shows at a time.
#[derive(Clone, Debug)]
pub(super) enum AppPicker {
    /// A photo was opened with no usable app saved. The photo waits for the answer.
    Default(PathBuf),
    /// The tile menu's Open with: the file waits for a choice.
    OpenWith(PathBuf),
}

/// How long a tile must be held down to enter select mode.
const LONG_PRESS: Duration = Duration::from_millis(500);

/// A tile press that is waiting to become a long press or a click.
#[derive(Clone, Copy)]
pub(super) struct Press {
    index: usize,
    seq: u64,
}

/// Left mouse button state, written from the raw event stream. Select mode
/// reads it to check every tile the pointer passes over while dragging.
static LEFT_DOWN: AtomicBool = AtomicBool::new(false);

/// State of the Map tab. The image is built on the blocking pool, once per visit.
#[derive(Clone, Debug)]
pub enum MapState {
    Idle,
    Loading,
    Ready {
        points: Arc<Vec<map::MapPoint>>,
        count: usize,
    },
    Failed(String),
}

/// What the map load sends back to the app: every photo with a location.
#[derive(Clone, Debug)]
pub struct MapData {
    pub points: Vec<map::MapPoint>,
}

fn tabs_model() -> (
    cosmic::widget::segmented_button::SingleSelectModel,
    Vec<(Tab, cosmic::widget::segmented_button::Entity)>,
) {
    let model = cosmic::widget::segmented_button::Model::builder()
        .insert(|b| b.text("Recents").data(Tab::Recents).activate())
        .insert(|b| b.text("Favourites").data(Tab::Favourites))
        .insert(|b| b.text("Private").data(Tab::Censored))
        .insert(|b| b.text("Map").data(Tab::Map))
        .build();
    let ids = model
        .iter()
        .filter_map(|id| model.data::<Tab>(id).copied().map(|tab| (tab, id)))
        .collect();
    (model, ids)
}

pub struct App {
    core: Core,
    pub config: Config,
    /// Scanned library, visible items, duplicate scans and thumbnail counts.
    pub library: LibraryState,
    /// Layout, scroll offsets and tile loads.
    pub gallery: GalleryState,
    /// Hover, multi-select and drag state.
    pub selection: SelectionState,
    /// Search sidebar query and label index.
    pub search: SearchState,
    /// Active install/labeling jobs.
    pub labeling: LabelingState,
    /// Settings dialog and its editable draft.
    pub settings: SettingsState,
    /// The single open modal dialog, if any.
    pub dialog: DialogState,
    /// The Map tab image and tile state.
    pub map: MapViewState,
    pub photo_apps: Vec<crate::apps::App>,
    pub photo_app_labels: Vec<String>,
    pub video_apps: Vec<crate::apps::App>,
    pub blurred: HashMap<PathBuf, Handle>,
    pub tabs: cosmic::widget::segmented_button::SingleSelectModel,
    tab_ids: Vec<(Tab, cosmic::widget::segmented_button::Entity)>,
    pub active_tab: Tab,
    pub scanning: bool,
    pub scan_progress: Arc<ScanProgress>,
    pub toasts: Toasts<Message>,
    undo_stack: Vec<PathBuf>,
    pub menu_popup: Option<iced::window::Id>,
}

impl cosmic::Application for App {
    type Executor = executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = "com.dreamingmadness.CosmicGallery";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Self::Message>) {
        let config = config::load();
        Self::from_config(core, config)
    }

    fn header_start(&self) -> Vec<Element<'_, Self::Message>> {
        ui::header_start(self.search_available(), self.search.open)
    }

    fn header_end(&self) -> Vec<Element<'_, Self::Message>> {
        ui::header_end(self.config.sort, self.config.startup)
    }

    fn header_center(&self) -> Vec<Element<'_, Self::Message>> {
        vec![cosmic::widget::tab_bar::horizontal(&self.tabs)
            .on_activate(Message::TabActivated)
            .into()]
    }

    /// Settings dialog, or the delete confirmation, rendered centered by libcosmic.
    fn dialog(&self) -> Option<Element<'_, Self::Message>> {
        if let Some(d) = self.dialog.pin() {
            return Some(ui::pin::view(d));
        }
        if let Some(pairs) = self.dialog.duplicate_pairs() {
            return Some(ui::duplicates::view(pairs));
        }
        if self.dialog.copies_open() {
            return Some(ui::duplicates::copies_view(
                self.library.copy_scan.groups.len(),
                self.library.copy_scan.extra_copies(),
            ));
        }
        match self.dialog.app_picker() {
            Some(AppPicker::Default(_)) => return Some(ui::photo_app::view(&self.photo_apps)),
            Some(AppPicker::OpenWith(path)) => {
                let apps = if media::is_video(path) {
                    &self.video_apps
                } else {
                    &self.photo_apps
                };
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return Some(ui::photo_app::open_with_view(apps, &name));
            }
            None => {}
        }
        if let Some(d) = self.dialog.timestamp() {
            return Some(ui::timestamp::view(d));
        }
        if self.settings.open {
            return Some(ui::settings::view(self));
        }
        if let Some(index) = self.dialog.delete_one() {
            if let Some(name) = self
                .library
                .items
                .get(index)
                .and_then(|item| item.path.file_name())
                .map(|n| n.to_string_lossy().into_owned())
            {
                return Some(context::delete_dialog(name));
            }
        }
        if self.dialog.delete_selected() {
            return Some(context::delete_selected_dialog(
                self.selection.selected.len(),
            ));
        }
        None
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        self.handle_message(message)
    }

    fn on_close_requested(&self, id: iced::window::Id) -> Option<Self::Message> {
        Some(Message::MenuClosed(id))
    }

    fn subscription(&self) -> iced::Subscription<Self::Message> {
        let mut subs = vec![iced::window::resize_events()
            .map(|(_, size)| Message::WindowResized(size.width, size.height))];
        if self.scanning {
            subs.push(iced::time::every(Duration::from_millis(250)).map(|_| Message::ScanTick));
        }
        if self.library.thumb_progress.running.load(Ordering::Relaxed) {
            subs.push(iced::time::every(Duration::from_millis(500)).map(|_| Message::ThumbTick));
        }
        if self.labeling.install_engine.is_some()
            || labeling::is_active(self.labeling.label.state())
        {
            subs.push(iced::time::every(Duration::from_millis(500)).map(|_| Message::JobTick));
        }
        if matches!(self.map.state, MapState::Loading) {
            subs.push(iced::time::every(Duration::from_millis(400)).map(|_| Message::MapTick));
        }
        if self.library.uncached_dirty {
            subs.push(iced::time::every(Duration::from_secs(2)).map(|_| Message::UncachedTick));
        }
        subs.push(iced::event::listen_with(track_input));
        iced::Subscription::batch(subs)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let _profile = crate::profile::scope(&crate::profile::VIEW);
        ui::view(self)
    }
}

/// The 4×4 blurred preview of each file: its square preview, shrunk to 4×4.
/// The grid stretches it back up, which gives the blur.
fn blur_all(items: Vec<MediaItem>) -> Vec<(PathBuf, Handle)> {
    items
        .into_iter()
        .filter_map(|item| {
            let (tile, _) = decode::load(&item, LoadKind::TinyDecode);
            let tile = tile?;
            let img = image::RgbaImage::from_raw(tile.width, tile.height, tile.rgba)?;
            let small = image::imageops::resize(&img, 4, 4, image::imageops::FilterType::Triangle);
            Some((item.path, Handle::from_rgba(4, 4, small.into_raw())))
        })
        .collect()
}

impl App {
    pub(crate) fn from_config(core: Core, config: Config) -> (Self, Task<Message>) {
        let gap_px = config.gap;
        let hide_dupes = config.hide_iphone_dupes;
        let hide_copies = config.hide_duplicate_copies;
        let config_theme = config.theme;
        let draft_search_engine = config.search_engine;
        let draft_video_label_mode = config.video_label_mode;
        let video_sample_secs = config.video_sample_secs;
        let video_max_frames = config.video_max_frames;
        let auto_resume = matches!(
            config.label_state,
            LabelRunState::Running | LabelRunState::Paused
        );
        let initial_label_state = match config.label_state {
            LabelRunState::Stopped => LabelRunState::Stopped,
            _ => LabelRunState::Idle,
        };
        let tabs_model = tabs_model();
        let photo_apps = crate::apps::apps_for(false, &config.custom_apps);
        let video_apps = crate::apps::apps_for(true, &config.custom_apps);
        let photo_app_labels: Vec<String> = photo_apps.iter().map(|a| a.name.clone()).collect();
        let mut app = Self {
            core,
            config,
            library: LibraryState {
                all: Vec::new(),
                items: Vec::new(),
                hidden_copies: HashSet::new(),
                duplicate_count: 0,
                copy_scan: duplicates::CopyScan::default(),
                uncached: 0,
                thumb_failed: 0,
                thumb_progress: Arc::new(thumbs::Progress::default()),
                uncached_dirty: false,
            },
            gallery: GalleryState {
                layout: Layout::default(),
                cols: layout::columns_for(
                    DEFAULT_WIDTH - GALLERY_CHROME_W,
                    layout::TILE,
                    f64::from(gap_px),
                ),
                tile: layout::TILE,
                window_w: DEFAULT_WIDTH,
                gap: f64::from(gap_px),
                scroll_y: 0.0,
                viewport_h: DEFAULT_HEIGHT - HEADER_CHROME_H,
                tiny: HashMap::new(),
                full: HashMap::new(),
                failed: HashSet::new(),
                inflight: HashMap::new(),
                next_job: 0,
                saved_scroll: HashMap::new(),
                scroll_restore: None,
                pending_scroll: None,
                startup_pending: true,
                alt_held: false,
            },
            selection: SelectionState {
                hovered: None,
                select_mode: false,
                selected: HashSet::new(),
                stroke: None,
                press: None,
                next_press: 0,
            },
            search: SearchState {
                open: false,
                query: String::new(),
                labels: HashMap::new(),
                labels_offset: 0,
                labels_engine: SearchEngine::None,
                match_count: 0,
                total_count: 0,
                labeled_count: 0,
            },
            labeling: LabelingState {
                install: Arc::new(labeling::InstallControl::default()),
                install_engine: None,
                label: Arc::new(labeling::LabelControl::new(1, initial_label_state)),
                next_label_id: 1,
                auto_resume,
                pending_engine: None,
            },
            settings: SettingsState {
                open: false,
                draft: SettingsDraft {
                    locations: Vec::new(),
                    location_input: String::new(),
                    excluded: Vec::new(),
                    excluded_input: String::new(),
                    theme: config_theme,
                    gap: gap_px,
                    hide_dupes,
                    hide_copies,
                    photo_app: None,
                    search_engine: draft_search_engine,
                    video_label_mode: draft_video_label_mode,
                    video_sample_secs: video_sample_secs,
                    video_max_frames: video_max_frames,
                },
            },
            dialog: DialogState::None,
            map: MapViewState {
                state: MapState::Idle,
                geo_progress: Arc::new(geo::Progress::default()),
                tiles: HashMap::new(),
                pending: HashSet::new(),
            },
            photo_apps,
            photo_app_labels,
            video_apps,
            blurred: HashMap::new(),
            tabs: tabs_model.0,
            tab_ids: tabs_model.1,
            active_tab: Tab::Recents,
            scanning: false,
            scan_progress: Arc::new(ScanProgress::default()),
            toasts: Toasts::new(Message::CloseToast),
            undo_stack: Vec::new(),
            menu_popup: None,
        };
        let title = match app.core.main_window_id() {
            Some(id) => app.set_window_title("COSMIC Gallery".to_string(), id),
            None => Task::none(),
        };
        let scan = app.scan();
        let theme = cosmic::command::set_theme(theme_for(app.config.theme));
        (app, cosmic::task::batch(vec![title, scan, theme]))
    }
}

/// Opens the native file chooser to pick an executable. The answer is wrapped in
/// `done`: `None` when the chooser was cancelled or yielded no local file.
fn choose_program(done: fn(Option<PathBuf>) -> Message) -> Task<Message> {
    let dialog = cosmic::dialog::file_chooser::open::Dialog::new().title("Choose an application");
    cosmic::task::future(async move {
        match dialog.open_file().await {
            Ok(response) => done(
                response
                    .url()
                    .to_file_path()
                    .ok()
                    .filter(|path| !path.as_os_str().is_empty()),
            ),
            Err(_) => done(None),
        }
    })
}

/// Shows `path` in the file manager with the file selected, through the
/// freedesktop FileManager1 interface. Falls back to opening its folder through
/// the desktop portal when no file manager provides that interface.
async fn show_in_folder(path: &std::path::Path) -> Result<(), String> {
    let uri = url::Url::from_file_path(path).map_err(|_| "invalid file path".to_string())?;
    match file_manager_show_items(uri.as_str()).await {
        Ok(()) => Ok(()),
        Err(_) => {
            let folder = path
                .parent()
                .ok_or_else(|| "the file has no parent folder".to_string())?;
            open_folder_with_portal(folder).await
        }
    }
}

/// Calls `org.freedesktop.FileManager1.ShowItems` on the session bus: the
/// standard "show this file in its folder" request. Nautilus, Dolphin, Thunar,
/// Nemo and COSMIC Files (`cosmic-files-applet`) answer it by opening the
/// containing folder and selecting the file.
async fn file_manager_show_items(uri: &str) -> Result<(), String> {
    use ashpd::zbus;
    let connection = zbus::Connection::session()
        .await
        .map_err(|e| e.to_string())?;
    connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            "ShowItems",
            &(vec![uri], ""),
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opens a folder in the desktop's file manager, through the XDG desktop portal.
async fn open_folder_with_portal(folder: &std::path::Path) -> Result<(), String> {
    let directory = std::fs::File::open(folder).map_err(|e| e.to_string())?;
    ashpd::desktop::open_uri::OpenDirectoryRequest::default()
        .send(&directory)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Changes the capture time of each file to the local wall-clock time `wall`
/// and returns the refreshed library entries. Files that could not be changed
/// are counted in the error string.
fn stamp_items(paths: &[PathBuf], wall: i64) -> (Vec<MediaItem>, Option<String>) {
    let mut items = Vec::new();
    let mut failed = 0usize;
    for path in paths {
        let is_video = media::is_video(path);
        match crate::stamp::set_capture_time(path, is_video, wall) {
            Ok(()) => {
                // The date cache is updated too. Re-reading the file would give
                // the old date for formats with no embedded date, because it
                // falls back to the file's creation time, which stamping leaves
                // unchanged.
                match media::record_wall(path, wall) {
                    Some(item) => items.push(item),
                    None => failed += 1,
                }
            }
            Err(_) => failed += 1,
        }
    }
    if !items.is_empty() {
        // The files' mtimes changed; keep their existing tags valid.
        let _ = crate::labeling::update_label_times(&items);
    }
    let error = (failed > 0).then(|| format!("{failed} could not be changed"));
    (items, error)
}

/// Opens a file with the desktop's default app, through the XDG desktop portal.
fn open_file(path: PathBuf) -> Task<Message> {
    cosmic::task::future(async move { Message::OpenFinished(open_with_portal(&path).await) })
}

async fn open_with_portal(path: &std::path::Path) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    ashpd::desktop::open_uri::OpenFileRequest::default()
        .send_file(&file)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The libcosmic theme for a preference.
fn theme_for(pref: ThemePref) -> cosmic::Theme {
    match pref {
        ThemePref::MatchDesktop => cosmic::theme::system_preference(),
        ThemePref::Dark => cosmic::Theme::dark(),
        ThemePref::Light => cosmic::Theme::light(),
    }
}

fn to_handle(tile: Tile) -> Handle {
    Handle::from_rgba(tile.width, tile.height, tile.rgba)
}

impl App {}

/// Last window-space cursor position, written from the raw event stream.
/// It lives in a static rather than app state, so mouse movement never
/// triggers an update or a redraw.
static CURSOR: std::sync::Mutex<(f32, f32)> = std::sync::Mutex::new((0.0, 0.0));

/// Runs one load and returns `(tiny, full)`.
///
/// Cached previews are read straight away, with no decode permit and no waiting.
/// Anything that decodes a source file takes a permit from `gate()`. Visible
/// decodes count as pending, and off-screen decodes wait until none are pending.
async fn run_load(
    item: MediaItem,
    kind: LoadKind,
    visible: bool,
    cancel: Arc<AtomicBool>,
) -> (Option<Tile>, Option<Tile>) {
    if kind != LoadKind::Full {
        let cached = item.clone();
        if let Ok(Some(tiny)) =
            tokio::task::spawn_blocking(move || decode::cached_preview(&cached)).await
        {
            return (Some(tiny), None);
        }
    }
    if kind == LoadKind::TinyCached {
        // Cache miss: nothing to show yet. The visible full load will make it.
        return (None, None);
    }

    if !visible {
        let mut pending = visible_pending().subscribe();
        let _ = pending.wait_for(|n| *n == 0).await;
    }
    let _visible = visible.then(VisibleGuard::new);
    let _permit = gate().acquire().await.ok();
    if cancel.load(Ordering::Relaxed) {
        return (None, None);
    }
    // A decode past the timeout gives up its permit, and the tile shows its
    // extension. The stuck thread stays on tokio's blocking pool.
    match tokio::time::timeout(
        JOB_TIMEOUT,
        tokio::task::spawn_blocking(move || decode::load(&item, kind)),
    )
    .await
    {
        Ok(Ok(result)) => result,
        _ => (None, None),
    }
}

/// Most recent single-file deletions kept for Ctrl+Z.
const UNDO_LIMIT: usize = 20;

/// Ctrl is held, written from the keyboard stream and read by the wheel handler.
static CTRL_HELD: AtomicBool = AtomicBool::new(false);
/// Alt is held, for the tile tag tooltip.
static ALT_HELD: AtomicBool = AtomicBool::new(false);

fn track_input(
    event: iced::Event,
    _status: iced::event::Status,
    window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            if let Ok(mut cursor) = CURSOR.lock() {
                *cursor = (position.x, position.y);
            }
            None
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(button)) => {
            if button == iced::mouse::Button::Left {
                LEFT_DOWN.store(true, Ordering::Relaxed);
            }
            Some(Message::PointerPressed(window))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(button)) => {
            if button == iced::mouse::Button::Left {
                LEFT_DOWN.store(false, Ordering::Relaxed);
            }
            None
        }
        // A release outside the window is never delivered; leaving clears the state.
        iced::Event::Mouse(iced::mouse::Event::CursorLeft) => {
            LEFT_DOWN.store(false, Ordering::Relaxed);
            None
        }
        iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) => {
            CTRL_HELD.store(modifiers.control(), Ordering::Relaxed);
            let alt = modifiers.alt();
            if ALT_HELD.swap(alt, Ordering::Relaxed) != alt {
                Some(Message::AltChanged(alt))
            } else {
                None
            }
        }
        iced::Event::Mouse(iced::mouse::Event::WheelScrolled { delta })
            if CTRL_HELD.load(Ordering::Relaxed) =>
        {
            let dy = match delta {
                iced::mouse::ScrollDelta::Lines { y, .. }
                | iced::mouse::ScrollDelta::Pixels { y, .. } => y,
            };
            (dy != 0.0).then(|| Message::Zoom(dy > 0.0))
        }
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Delete),
            ..
        }) => Some(Message::DeleteKey),
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            ..
        }) => Some(Message::EscapePressed),
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter),
            ..
        }) => Some(Message::EnterPressed),
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Character(c),
            ..
        }) if CTRL_HELD.load(Ordering::Relaxed) && c.as_str().eq_ignore_ascii_case("z") => {
            Some(Message::UndoDelete)
        }
        _ => None,
    }
}

impl App {
    fn close_pin(&mut self) {
        if matches!(self.dialog, DialogState::Pin(_)) {
            self.dialog = DialogState::None;
        }
    }
    fn close_dupes(&mut self) {
        if matches!(self.dialog, DialogState::DuplicatePairs(_)) {
            self.dialog = DialogState::None;
        }
    }
    fn close_copies(&mut self) {
        if matches!(self.dialog, DialogState::DuplicateCopies) {
            self.dialog = DialogState::None;
        }
    }
    fn close_app_picker(&mut self) {
        if matches!(self.dialog, DialogState::AppPicker(_)) {
            self.dialog = DialogState::None;
        }
    }
    fn close_timestamp(&mut self) {
        if matches!(self.dialog, DialogState::Timestamp(_)) {
            self.dialog = DialogState::None;
        }
    }
    fn close_delete_one(&mut self) {
        if matches!(self.dialog, DialogState::DeleteOne(_)) {
            self.dialog = DialogState::None;
        }
    }
    fn close_delete_selected(&mut self) {
        if matches!(self.dialog, DialogState::DeleteSelected) {
            self.dialog = DialogState::None;
        }
    }
    fn take_app_picker(&mut self) -> Option<AppPicker> {
        if matches!(self.dialog, DialogState::AppPicker(_)) {
            if let DialogState::AppPicker(p) =
                std::mem::replace(&mut self.dialog, DialogState::None)
            {
                return Some(p);
            }
        }
        None
    }
    fn set_pin(&mut self, d: pin::Dialog) {
        self.dialog = DialogState::Pin(d);
    }
    fn set_timestamp(&mut self, d: crate::ui::timestamp::Dialog) {
        self.dialog = DialogState::Timestamp(d);
    }
    fn set_delete_one(&mut self, i: usize) {
        self.dialog = DialogState::DeleteOne(i);
    }
    fn set_app_picker(&mut self, p: AppPicker) {
        self.dialog = DialogState::AppPicker(p);
    }
}

#[cfg(test)]
mod tests;
