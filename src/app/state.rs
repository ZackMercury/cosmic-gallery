//! Application substates. `App` is only the coordinator; each substate owns a
//! cohesive slice of state and exposes behavior in its feature module.

use super::{AppPicker, MapState, Press, Tab};
use crate::config::{SearchEngine, ThemePref, VideoLabelMode};
use crate::decode::LoadKind;
use crate::duplicates;
use crate::geo;
use crate::labeling;
use crate::layout::Layout;
use crate::media::MediaItem;
use crate::pin;
use crate::thumbs;
use cosmic::iced::widget::image::Handle;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// The scanned library and its derived grid membership.
pub struct LibraryState {
    /// Every scanned file, including ones hidden from the grid.
    pub all: Vec<MediaItem>,
    /// Visible library in the configured sort order; indices are item ids.
    pub items: Vec<MediaItem>,
    /// Files hidden by the current settings. A change here rebuilds the grid.
    pub hidden_copies: HashSet<PathBuf>,
    /// Duplicate pairs in `all`. Drives the notice and the Settings button.
    pub duplicate_count: usize,
    /// Identical copies in other folders, from the background scan.
    pub copy_scan: duplicates::CopyScan,
    /// Library files whose 50 px preview is not cached.
    pub uncached: usize,
    /// Library files whose preview cannot be decoded.
    pub thumb_failed: usize,
    /// Progress of the thumbnail caching job.
    pub thumb_progress: Arc<thumbs::Progress>,
    /// A decode finished since the last thumbnail count.
    pub uncached_dirty: bool,
}

/// Gallery layout, scroll and tile-loading state.
pub struct GalleryState {
    pub layout: Layout,
    pub cols: usize,
    pub tile: f64,
    pub window_w: f64,
    pub gap: f64,
    pub scroll_y: f64,
    pub viewport_h: f64,
    pub tiny: HashMap<usize, Handle>,
    pub full: HashMap<usize, Handle>,
    pub failed: HashSet<usize>,
    pub inflight: HashMap<(usize, LoadKind), super::Inflight>,
    pub next_job: u64,
    pub saved_scroll: HashMap<Tab, f64>,
    pub scroll_restore: Option<f64>,
    pub pending_scroll: Option<f64>,
    pub startup_pending: bool,
    pub alt_held: bool,
}

/// Tile hover, multi-select mode and drag/press state.
pub struct SelectionState {
    pub hovered: Option<usize>,
    pub select_mode: bool,
    pub selected: HashSet<usize>,
    pub stroke: Option<bool>,
    pub press: Option<Press>,
    pub next_press: u64,
}

/// Map tab image state.
pub struct MapViewState {
    pub state: MapState,
    pub geo_progress: Arc<geo::Progress>,
    pub tiles: HashMap<(u32, i64, i64), Handle>,
    pub pending: HashSet<(u32, i64, i64)>,
}

/// Search sidebar query, label index and result counts.
pub struct SearchState {
    pub open: bool,
    pub query: String,
    pub labels: HashMap<String, labeling::LabelEntry>,
    pub labels_offset: u64,
    pub labels_engine: SearchEngine,
    pub match_count: usize,
    pub total_count: usize,
    pub labeled_count: usize,
}

/// Active download/labeling jobs shown in Settings and the header progress bar.
pub struct LabelingState {
    pub install: Arc<labeling::InstallControl>,
    pub install_engine: Option<SearchEngine>,
    pub label: Arc<labeling::LabelControl>,
    pub next_label_id: u64,
    pub auto_resume: bool,
    pub pending_engine: Option<SearchEngine>,
}

/// Settings dialog open flag and its editable draft.
pub struct SettingsState {
    pub open: bool,
    pub draft: SettingsDraft,
}

/// All Settings fields are edited here and copied into `Config` on Save.
#[derive(Clone)]
pub struct SettingsDraft {
    pub locations: Vec<PathBuf>,
    pub location_input: String,
    pub excluded: Vec<PathBuf>,
    pub excluded_input: String,
    pub theme: ThemePref,
    pub gap: u32,
    pub hide_dupes: bool,
    pub hide_copies: bool,
    pub photo_app: Option<String>,
    pub search_engine: SearchEngine,
    pub video_label_mode: VideoLabelMode,
    pub video_sample_secs: u32,
    pub video_max_frames: u32,
}

impl SettingsDraft {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            locations: config.media_locations.clone(),
            location_input: String::new(),
            excluded: config.excluded_locations.clone(),
            excluded_input: String::new(),
            theme: config.theme,
            gap: config.gap,
            hide_dupes: config.hide_iphone_dupes,
            hide_copies: config.hide_duplicate_copies,
            photo_app: config.photo_app.clone(),
            search_engine: config.search_engine,
            video_label_mode: config.video_label_mode,
            video_sample_secs: config.video_sample_secs,
            video_max_frames: config.video_max_frames,
        }
    }
}

/// Exactly one modal dialog can be open at a time.
pub enum DialogState {
    None,
    Pin(pin::Dialog),
    DuplicatePairs(usize),
    DuplicateCopies,
    AppPicker(AppPicker),
    Timestamp(crate::ui::timestamp::Dialog),
    DeleteOne(usize),
    DeleteSelected,
}

impl Default for DialogState {
    fn default() -> Self {
        Self::None
    }
}

impl DialogState {
    pub fn pin(&self) -> Option<&pin::Dialog> {
        match self {
            Self::Pin(d) => Some(d),
            _ => None,
        }
    }
    pub fn pin_mut(&mut self) -> Option<&mut pin::Dialog> {
        match self {
            Self::Pin(d) => Some(d),
            _ => None,
        }
    }
    pub fn duplicate_pairs(&self) -> Option<usize> {
        match self {
            Self::DuplicatePairs(n) => Some(*n),
            _ => None,
        }
    }
    pub fn copies_open(&self) -> bool {
        matches!(self, Self::DuplicateCopies)
    }
    pub fn app_picker(&self) -> Option<&AppPicker> {
        match self {
            Self::AppPicker(p) => Some(p),
            _ => None,
        }
    }
    pub fn timestamp(&self) -> Option<&crate::ui::timestamp::Dialog> {
        match self {
            Self::Timestamp(d) => Some(d),
            _ => None,
        }
    }
    pub fn timestamp_mut(&mut self) -> Option<&mut crate::ui::timestamp::Dialog> {
        match self {
            Self::Timestamp(d) => Some(d),
            _ => None,
        }
    }
    pub fn delete_one(&self) -> Option<usize> {
        match self {
            Self::DeleteOne(i) => Some(*i),
            _ => None,
        }
    }
    pub fn take_delete_one(&mut self) -> Option<usize> {
        if matches!(self, Self::DeleteOne(_)) {
            if let Self::DeleteOne(i) = std::mem::replace(self, Self::None) {
                return Some(i);
            }
        }
        None
    }
    pub fn delete_selected(&self) -> bool {
        matches!(self, Self::DeleteSelected)
    }
}
