//! Messages handled by `App::update`.

use crate::app::MapData;
use crate::config::SortOrder;
use crate::decode::{LoadKind, Tile};
use crate::media::MediaItem;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum Message {
    // settings dialog
    OpenSettings,
    CloseSettings,
    /// Text typed into the settings dialog's folder field.
    SettingsInput(String),
    /// Gap slider in the settings dialog, in pixels.
    SettingsGap(u32),
    /// Checkbox in the settings dialog: hide iPhone cropped duplicates.
    SettingsHideDupes(bool),
    /// Header button: open the iPhone duplicates dialog.
    OpenDuplicates,
    CancelDuplicates,
    /// Remove the non-prioritized member of every complete pair.
    ResolveDuplicates(crate::duplicates::Keep),
    DuplicatesTrashed {
        trashed: Vec<PathBuf>,
        error: Option<String>,
    },
    /// Settings checkbox: hide duplicate copies.
    SettingsHideCopies(bool),
    /// Settings button: open the duplicate-copies dialog.
    OpenCopies,
    CancelCopies,
    /// Remove every copy that the rule does not keep.
    ResolveCopies(crate::duplicates::CopyKeep),
    /// Background scan finished: identical copies and folder counts.
    CopiesFound(crate::duplicates::CopyScan),
    /// Settings button: cache every missing thumbnail in the library.
    CacheAllThumbs,
    /// Periodic redraw while the caching job runs.
    ThumbTick,
    /// Recount thumbnails after scrolling decoded some, so the label drops.
    UncachedTick,
    /// The caching job finished.
    ThumbsCacheDone,
    /// Result of counting library files without a cached preview.
    UncachedCounted(crate::thumbs::Status),
    /// Add the typed path to the folder list.
    AddTypedLocation,
    /// Open the native folder chooser from the settings dialog.
    PickFolder,
    /// The chooser was closed without picking a folder.
    PickCancelled,
    /// A folder chosen in the chooser, to add to the list.
    LocationPicked(PathBuf),
    /// Remove the folder at this index from the list.
    RemoveLocation(usize),
    /// Save the folder list and rescan.
    SaveSettings,
    // search sidebar and local search engines
    /// Header magnifier button: open or close the search sidebar.
    ToggleSearchSidebar,
    /// The search sidebar's close button was pressed.
    CloseSearchSidebar,
    /// Text typed into the search sidebar field.
    SearchQuery(String),
    /// Settings Search subpanel: engine dropdown, index into `ui::settings::SEARCH_ENGINES`.
    SettingsSearchEngine(usize),
    /// Settings Search subpanel: video labeling mode dropdown, index into `ui::settings::VIDEO_MODES`.
    SettingsVideoMode(usize),
    /// Settings Search subpanel: seconds between sampled video frames.
    SettingsVideoSecs(u32),
    /// Settings Search subpanel: maximum frames sampled per video.
    SettingsVideoMaxFrames(u32),
    /// Settings Search subpanel: download and install the selected engine.
    InstallEngine(crate::config::SearchEngine),
    /// The download/install finished.
    InstallDone {
        engine: crate::config::SearchEngine,
        result: Result<(), String>,
    },
    /// Settings Search subpanel: label all media with the installed engine.
    LabelMedia,
    /// Settings Search subpanel: pause the running labeling job.
    PauseLabeling,
    /// Settings Search subpanel: resume a paused or stopped labeling job.
    ResumeLabeling,
    /// Settings Search subpanel: stop the labeling job and free its runtimes.
    StopLabeling,
    /// Settings Search subpanel: clear the selected engine's labels and label
    /// every media item again from scratch.
    RelabelAll,
    /// Settings Search subpanel: clear the selected engine's labels.
    ClearLabels,
    /// The labeling worker exited (its final state is in the shared control).
    LabelWorkerExited(u64),
    /// Periodic redraw while an install or labeling job is active.
    JobTick,
    // header menu
    SetSort(SortOrder),
    // scanning
    Rescan,
    /// Scan finished; items are in the order `App` applies.
    Scanned(Vec<MediaItem>),
    ScanError(String),
    /// Periodic redraw while scanning, so the progress counters update.
    ScanTick,
    // gallery
    WindowResized(f32, f32),
    /// The gallery scrolled: absolute y offset and visible height.
    Scrolled {
        y: f32,
        height: f32,
    },
    /// Runs one frame after a programmatic scroll so the scrollable, possibly
    /// recreated by a view-structure change, lands at the saved offset.
    ScrollSync,
    /// A load for `index` finished. `None` tiles mean the work was cancelled,
    /// not cached yet, or failed; see `App::update` for how each is handled.
    TileReady {
        index: usize,
        kind: LoadKind,
        /// Which load produced this result. See `App::inflight`.
        job: u64,
        tiny: Option<Tile>,
        full: Option<Tile>,
    },
    ItemClicked(usize),
    OpenVideo(PathBuf),
    OpenImage(PathBuf),
    /// Result of opening a file through the desktop portal.
    OpenFinished(Result<(), String>),
    /// Picker: use the app at this index of the photo app list for photos.
    PickPhotoApp(usize),
    /// Picker: close without choosing.
    CancelPhotoPicker,
    /// Picker: choose the app from the filesystem (An AppImage or portable app).
    PhotoPickerChooseApp,
    /// The file chooser's answer for the picker: a program path, or `None` when cancelled.
    PhotoPickerAppChosen(Option<PathBuf>),
    /// Settings: draft choice of the photo app, by index.
    SettingsPhotoApp(usize),
    /// Settings: choose the photo app from the filesystem.
    SettingsChooseApp,
    /// The file chooser's answer for Settings: a program path, or `None` when cancelled.
    SettingsAppChosen(Option<PathBuf>),
    // tile context menu: open with
    /// Tile menu: choose an app for this file.
    OpenWith(usize),
    /// Open with dialog: open the waiting file with the app at this index.
    OpenWithPick(usize),
    /// Open with dialog: close without opening.
    OpenWithCancel,
    /// Open with dialog: choose the app from the filesystem.
    OpenWithChooseApp,
    /// The file chooser's answer for the Open with dialog: a program path, or `None`.
    OpenWithAppChosen(Option<PathBuf>),
    /// Tile menu: show this file selected in the file manager.
    ShowInFolder(usize),
    /// Result of showing the file in its folder.
    ShowInFolderFinished(Result<(), String>),
    // tile context menu
    /// Right-click on a tile: open the menu at the window cursor.
    OpenMenu(usize),
    /// The compositor closed the menu popup.
    MenuClosed(cosmic::iced::window::Id),
    /// A mouse button was pressed in the window `id`. Closes the menu unless the press was inside it.
    PointerPressed(cosmic::iced::window::Id),
    /// Escape was pressed. Closes the menu.
    EscapePressed,
    /// Alt modifier state changed (used for the tile tag tooltip).
    AltChanged(bool),
    /// Enter key: confirms the delete modal when it is open.
    EnterPressed,
    /// Ctrl+Z: restore the most recent single-file deletion from the Trash.
    UndoDelete,
    /// Result of an undo: the restored library entry, or the error.
    Restored(Result<crate::media::MediaItem, String>),
    /// A tile was pressed while the menu was open. Closes the menu and does nothing else.
    DismissMenu,
    /// Ctrl+wheel: zoom in (true) or out (false).
    Zoom(bool),
    // select mode
    /// Left button pressed on a tile: starts the long-press timer, or toggles
    /// the tile in select mode.
    TilePressed(usize),
    /// Left button released on a tile: a click when no long press fired.
    TileReleased(usize),
    /// The long-press timer of press attempt `seq` fired.
    LongPress(u64),
    /// A tile's checkbox was toggled in select mode.
    ToggleSelect(usize),
    /// Leave select mode and clear the selection.
    ExitSelectMode,
    /// Bottom bar: open the "Change timestamp to" dialog for the selection.
    OpenTimestampDialog,
    /// Bottom bar: delete the selected files, after confirmation.
    AskDeleteSelected,
    /// The delete confirmation for the selection was accepted.
    ConfirmDeleteSelected,
    /// The selected files were moved to the Trash.
    SelectedTrashed {
        trashed: Vec<PathBuf>,
        error: Option<String>,
    },
    // "Change timestamp to" dialog
    /// A day was picked in the calendar.
    TimestampDate(jiff::civil::Date),
    /// The calendar moved to the previous month.
    TimestampPrevMonth,
    /// The calendar moved to the next month.
    TimestampNextMonth,
    /// Text typed into the time field.
    TimestampTime(String),
    TimestampApply,
    TimestampCancel,
    /// The timestamp change finished: refreshed library entries and an error,
    /// when some files could not be changed.
    TimestampsApplied {
        items: Vec<MediaItem>,
        error: Option<String>,
    },
    /// The pointer entered or left a tile. The Delete key acts on the hovered tile.
    TileHover(usize),
    TileUnhover(usize),
    /// Delete key pressed.
    DeleteKey,
    /// Copy as a file: JPEG for images, H.264 MP4 for videos.
    CopyAsFile(usize),
    /// Copy for chat: PNG for images, MP4 file reference for videos.
    CopyForChat(usize),
    /// A copy finished: the bytes for the clipboard, or an error message.
    CopyFinished(Result<crate::clip::Clip, String>),
    AskDelete(usize),
    ConfirmDelete,
    CancelDelete,
    /// A delete finished: the path that was moved to the Trash, or an error.
    Deleted(Result<PathBuf, String>),
    CloseToast(cosmic::widget::toaster::ToastId),
    // settings: theme, excluded folders
    /// Theme dropdown in settings: index into `ui::settings::THEMES`.
    SettingsTheme(usize),
    ExcludedInput(String),
    AddTypedExcluded,
    PickExcluded,
    ExcludedPicked(PathBuf),
    RemoveExcluded(usize),
    // header menu: startup position
    SetStartup(crate::config::StartPosition),
    /// Runs once after the first scan, to apply the startup position.
    StartupScroll,
    // PIN and censoring
    /// Settings: set the PIN, or change it when one exists.
    OpenPinSetup,
    PinInput(String),
    PinInputConfirm(String),
    PinSubmit,
    PinCancel,
    /// Tile menu: add or remove the file from Favourites.
    ToggleFavourite(usize),
    /// Tile menu: censor the file.
    CensorItem(usize),
    /// Tile menu: remove the censor, after the PIN.
    AskUncensor(usize),
    /// A header tab was pressed.
    TabActivated(cosmic::widget::segmented_button::Entity),
    /// Redraw while the map's locations are being read, so the progress count updates.
    MapTick,
    /// The map is ready (image and photo count), or failed with a reason.
    MapReady(Result<MapData, String>),
    /// The canvas view changed (zoom, pan, or first fit). The app fetches the tiles it needs.
    MapView {
        view: crate::map::Viewport,
        size: (f32, f32),
    },
    /// A photo on the map was clicked: index into the map's photo list.
    MapOpen(usize),
    /// A map tile finished loading (or failed, when `tile` is `None`).
    MapTileReady {
        key: (u32, i64, i64),
        tile: Option<crate::decode::Tile>,
    },
    /// Blurred previews are ready: path and 4×4 image.
    BlurReady(Vec<(PathBuf, cosmic::iced::widget::image::Handle)>),
}
