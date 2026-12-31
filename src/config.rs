//! Persisted user settings (`~/.config/cosmic-gallery/config.json`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Library order by capture date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortOrder {
    /// Oldest first.
    #[default]
    Ascending,
    /// Newest first.
    Descending,
}

/// Where the grid starts when the app opens. `Oldest` and `Recent` map to the
/// top or bottom of the grid depending on the sort order (see `at_top`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartPosition {
    Oldest,
    #[default]
    Recent,
}

impl StartPosition {
    /// True when the grid should start at the top. The oldest item is at the top
    /// when sorting ascending, and the newest is at the top when sorting descending.
    pub fn at_top(self, sort: SortOrder) -> bool {
        (self == StartPosition::Oldest) == (sort == SortOrder::Ascending)
    }
}

/// The local search engine used to tag media for sidebar search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    /// No search engine. Nothing is downloaded or run.
    #[default]
    None,
    /// SmilingWolf WD ViT Tagger v3 (ONNX, CPU).
    WaifuDiffusion,
    /// Gemma 4 E4B via llama.cpp (multimodal).
    Gemma4B,
}

/// Whether the background media-labeling job is active. Persisted so a paused
/// run resumes after the app restarts, while a stopped run waits for Resume.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelRunState {
    #[default]
    Idle,
    Running,
    Paused,
    Stopped,
}

/// How videos are labeled by a search engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoLabelMode {
    /// One frame from about one second into the video.
    #[default]
    FirstFrame,
    /// Sample one frame every `video_sample_secs` seconds, up to
    /// `video_max_frames` frames, and combine their tags.
    SampleFrames,
}

/// Colour theme: follow the desktop, or force dark or light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemePref {
    #[default]
    MatchDesktop,
    Dark,
    Light,
}

/// A PIN stored as a salted SHA-256 digest. The PIN itself is never written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRecord {
    pub salt: String,
    pub hash: String,
}

/// A program the user picked from disk (an AppImage or a portable app), so it
/// appears in the Open With lists beside the installed desktop entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomApp {
    /// File name without its extension, e.g. `Lens`.
    pub name: String,
    pub path: PathBuf,
}

/// `#[serde(default)]` keeps older config files loadable when fields are missing.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub media_locations: Vec<PathBuf>,
    /// Folders inside a media location that are skipped during the scan.
    pub excluded_locations: Vec<PathBuf>,
    pub sort: SortOrder,
    pub startup: StartPosition,
    pub theme: ThemePref,
    /// Pixels between tiles, horizontally and vertically.
    pub gap: u32,
    /// Hide `IMG_E####` cropped copies whose `IMG_####` original is in the same folder.
    pub hide_iphone_dupes: bool,
    /// Hide identical copies in other folders, keeping the copy in the larger folder.
    pub hide_duplicate_copies: bool,
    /// Files shown as a blurred preview. Opening or copying them needs the PIN.
    pub censored: Vec<PathBuf>,
    /// Paths the user marked as favourites ("Favourites" tab).
    pub favourites: Vec<PathBuf>,
    /// The PIN that unlocks censored files. `None` until one is set.
    pub pin: Option<PinRecord>,
    /// Desktop id of the app that opens photos (e.g. `org.gnome.eog.desktop`),
    /// or `custom:<path>` for a program picked from disk.
    /// `None` until the first photo is opened and the user picks one.
    pub photo_app: Option<String>,
    /// Programs the user picked from disk (AppImage or portable app).
    pub custom_apps: Vec<CustomApp>,
    /// Search engine used to tag media for the search sidebar.
    pub search_engine: SearchEngine,
    /// State of the media-labeling job, persisted across restarts.
    pub label_state: LabelRunState,
    /// Whether videos are labeled from one frame or from sampled frames.
    pub video_label_mode: VideoLabelMode,
    /// Seconds between sampled video frames when `video_label_mode` is SampleFrames.
    pub video_sample_secs: u32,
    /// Maximum sampled frames per video.
    pub video_max_frames: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // No default folder: another machine has no such path, and the empty
            // state asks the user to choose folders. The old default was a path
            // on the developer's disk.
            media_locations: Vec::new(),
            excluded_locations: Vec::new(),
            sort: SortOrder::Ascending,
            startup: StartPosition::Recent,
            theme: ThemePref::MatchDesktop,
            gap: 1,
            hide_iphone_dupes: false,
            hide_duplicate_copies: false,
            censored: Vec::new(),
            favourites: Vec::new(),
            pin: None,
            photo_app: None,
            custom_apps: Vec::new(),
            search_engine: SearchEngine::None,
            label_state: LabelRunState::Idle,
            video_label_mode: VideoLabelMode::FirstFrame,
            video_sample_secs: 5,
            video_max_frames: 8,
        }
    }
}

fn config_path() -> PathBuf {
    crate::paths::config_file()
}

/// Loads the saved config, filling in defaults for missing values.
pub fn load() -> Config {
    let Ok(bytes) = std::fs::read(config_path()) else {
        return Config::default();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Config::default();
    };
    let mut cfg: Config = serde_json::from_value(value.clone()).unwrap_or_default();
    // Older configs stored a single folder under `media_location`.
    if value.get("media_locations").is_none() {
        if let Some(old) = value.get("media_location").and_then(|v| v.as_str()) {
            cfg.media_locations = vec![PathBuf::from(old)];
        }
    }
    cfg
}

pub fn save(cfg: &Config) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec_pretty(cfg) {
        let _ = std::fs::write(path, json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_position_maps_to_grid_ends() {
        // Ascending: oldest is on top, newest at the bottom.
        assert!(StartPosition::Oldest.at_top(SortOrder::Ascending));
        assert!(!StartPosition::Recent.at_top(SortOrder::Ascending));
        // Descending: newest is on top, oldest at the bottom.
        assert!(StartPosition::Recent.at_top(SortOrder::Descending));
        assert!(!StartPosition::Oldest.at_top(SortOrder::Descending));
    }

    #[test]
    fn defaults_match_the_spec() {
        let cfg = Config::default();
        assert_eq!(cfg.sort, SortOrder::Ascending);
        assert_eq!(cfg.startup, StartPosition::Recent);
        assert_eq!(cfg.theme, ThemePref::MatchDesktop);
        assert!(cfg.pin.is_none() && cfg.censored.is_empty() && cfg.excluded_locations.is_empty());
        assert!(cfg.favourites.is_empty());
        assert!(cfg.media_locations.is_empty());
        assert_eq!(cfg.search_engine, SearchEngine::None);
        assert_eq!(cfg.label_state, LabelRunState::Idle);
        assert_eq!(cfg.video_label_mode, VideoLabelMode::FirstFrame);
    }
}
