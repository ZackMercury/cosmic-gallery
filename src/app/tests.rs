//! Test harness for driving `App` without a window.
//!
//! The harness constructs the real `App` from a `Config`, replaces the scan
//! result with a generated library, and dispatches real `Message`s through
//! `update`. Tasks are not executed (there is no runtime or renderer), but all
//! state transitions — including scroll state and delayed scroll syncs — are
//! exercised exactly as the app runs them.

use super::*;
use crate::config::{Config, SearchEngine, SortOrder, StartPosition};
use cosmic::iced::advanced::widget::Tree;
use cosmic::widget::Id;
use cosmic::Application;
use std::sync::OnceLock;

/// A scratch XDG config dir so `config::save` during tests never touches
/// `~/.config/cosmic-gallery` or `~/.cosmic-gallery`.
fn scratch_config_home() -> &'static std::path::Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "cosmic-gallery-harness-config-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(dir.join("cosmic-gallery"));
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        dir
    })
    .as_path()
}

fn media_item(i: usize, wall: i64) -> MediaItem {
    MediaItem {
        path: PathBuf::from(format!("/harness/library/photo-{i:04}.jpg")),
        is_video: false,
        mtime: 1_700_000_000 + i as i64,
        size: 10_000 + i as u64,
        wall,
    }
}

/// 200 photos spread across ten years, one per month-fold, so the grid is
/// tall enough to scroll far down.
fn sample_library(count: usize) -> Vec<MediaItem> {
    (0..count)
        .map(|i| {
            let year = 2010 + (i / 12) as i64;
            let month = (i % 12) as u32 + 1;
            let day = (i % 27) as u32 + 1;
            media_item(i, calendar::wall_from_parts(year, month, day, 12, 0, 0))
        })
        .collect()
}

struct Harness {
    app: App,
}

impl Harness {
    fn new(count: usize) -> Self {
        scratch_config_home();
        let mut config = Config::default();
        config.pin = Some(pin::make_record("1234"));
        config.sort = SortOrder::Ascending;
        config.startup = StartPosition::Recent;
        config.search_engine = SearchEngine::None;
        let items = sample_library(count);
        // Put some items in the Private tab so tab-switch scroll restoration
        // has a real, scrollable second grid.
        config.censored = items
            .iter()
            .take(count / 4)
            .map(|item| item.path.clone())
            .collect();
        let (mut app, _task) = App::from_config(Core::default(), config);
        app.scanning = false;
        app.library.all = items;
        app.gallery.viewport_h = 740.0;
        let _ = app.refresh_items();
        // Initial restore lands at 0; confirm it so the harness starts clean.
        let _ = app.update(Message::Scrolled {
            y: 0.0,
            height: 740.0,
        });
        Self { app }
    }

    fn dispatch(&mut self, message: Message) {
        let _ = self.app.update(message);
    }

    fn scroll_to(&mut self, y: f64) {
        let height = self.app.gallery.viewport_h as f32;
        self.dispatch(Message::Scrolled {
            y: y as f32,
            height,
        });
    }

    /// Simulates a freshly-created scrollable drawing at offset 0 before a
    /// programmatic restore has applied.
    fn scrollable_reports_zero(&mut self) {
        let height = self.app.gallery.viewport_h as f32;
        self.dispatch(Message::Scrolled { y: 0.0, height });
    }

    fn confirm_scroll(&mut self, y: f64) {
        let height = self.app.gallery.viewport_h as f32;
        self.dispatch(Message::Scrolled {
            y: y as f32,
            height,
        });
    }

    fn scroll_y(&self) -> f64 {
        self.app.gallery.scroll_y
    }
}

#[test]
fn harness_starts_scrolled_at_top_with_items() {
    let h = Harness::new(200);
    assert_eq!(h.app.library.items.len(), 200);
    assert_eq!(h.scroll_y(), 0.0);
    assert!(h.app.gallery.layout.total() > 5000.0);
}

#[test]
fn censoring_in_recents_leaves_scroll_untouched() {
    let mut h = Harness::new(200);
    h.scroll_to(5000.0);
    let before = h.scroll_y();
    let index = h
        .app
        .gallery
        .layout
        .items_in(before, h.app.gallery.viewport_h)
        .start;
    let path = h.app.library.items[index].path.clone();
    h.dispatch(Message::CensorItem(index));
    assert!(h.app.is_censored(&path));
    assert_eq!(h.scroll_y(), before);
    // No grid rebuild, so the tile indices (and selection) stay valid.
    assert_eq!(h.app.library.items.len(), 200);
}

#[test]
fn timestamp_change_keeps_scroll_even_when_the_top_item_moves() {
    let mut h = Harness::new(200);
    h.scroll_to(6000.0);
    let before = h.scroll_y();
    let top_index = h
        .app
        .gallery
        .layout
        .items_in(before, h.app.gallery.viewport_h)
        .start;
    let mut moved = h.app.library.items[top_index].clone();
    moved.wall = calendar::wall_from_parts(1990, 1, 15, 12, 0, 0);
    h.dispatch(Message::TimestampsApplied {
        items: vec![moved.clone()],
        error: None,
    });
    assert_eq!(h.scroll_y(), before);
    assert!(h.app.library.all.iter().any(|item| item.path == moved.path));
}

#[test]
fn switching_tabs_restores_each_tabs_scroll_and_ignores_a_fresh_zero_report() {
    let mut h = Harness::new(200);
    h.scroll_to(4500.0);
    let recents_scroll = h.scroll_y();

    let _ = h.app.show_tab(Tab::Censored);
    assert_eq!(h.app.active_tab, Tab::Censored);
    // First visit has no saved scroll for Private; it starts at the top.
    assert_eq!(h.scroll_y(), 0.0);
    h.confirm_scroll(0.0);
    h.scroll_to(1200.0);
    let private_scroll = h.scroll_y();

    let _ = h.app.show_tab(Tab::Recents);
    assert_eq!(h.app.active_tab, Tab::Recents);
    assert_eq!(h.scroll_y(), recents_scroll);
    // A recreated scrollable may report 0 before the delayed sync lands.
    h.scrollable_reports_zero();
    assert_eq!(h.scroll_y(), recents_scroll);
    // The delayed sync runs against the new tree and restores the offset.
    h.dispatch(Message::ScrollSync);
    assert_eq!(h.scroll_y(), recents_scroll);
    h.confirm_scroll(recents_scroll);

    let _ = h.app.show_tab(Tab::Censored);
    assert_eq!(h.scroll_y(), private_scroll);
}

#[test]
fn sort_change_leaves_scroll_untouched() {
    let mut h = Harness::new(200);
    h.scroll_to(3500.0);
    let before = h.scroll_y();
    h.dispatch(Message::SetSort(SortOrder::Ascending));
    assert_eq!(h.scroll_y(), before);
    assert_eq!(h.app.config.sort, SortOrder::Ascending);
}

#[test]
fn deleting_an_item_above_the_viewport_leaves_scroll_untouched() {
    let mut h = Harness::new(200);
    h.scroll_to(4000.0);
    let before = h.scroll_y();
    let _ = h.app.remove_item(0);
    assert_eq!(h.scroll_y(), before);
    assert_eq!(h.app.library.items.len(), 199);
}

#[test]
fn search_query_change_does_not_jump_the_scroll() {
    let mut h = Harness::new(200);
    h.scroll_to(3000.0);
    let before = h.scroll_y();
    h.dispatch(Message::SearchQuery(String::new()));
    assert_eq!(h.scroll_y(), before);
}

#[test]
fn view_tree_keys_the_gallery_host_across_a_notice_appearing_above_it() {
    // A notice above the grid must not recreate the gallery's widget-tree
    // subtree, or the scrollable state (and its offset) would reset to 0.
    // Two traps in iced matter here:
    // - plain `container(...).id(...)` is transparent to the tree; only
    //   `id_container` creates a keyed node;
    // - `Length::Fixed(0.0)` children are "void" and Column/Row drop them,
    //   removing the stable slot entirely.
    let mut h = Harness::new(200);
    let first = ui::view(&h.app);
    let mut tree = Tree::new(&first);
    drop(first);
    let host = Id::new("gallery-host");
    let before = tree
        .find(&host)
        .expect("gallery host must be a keyed tree node") as *const Tree;

    // Simulate the uncached notice appearing after a timestamp rewrite.
    h.app.library.uncached = 4;
    let mut second = ui::view(&h.app);
    tree.diff(&mut second);
    let after = tree
        .find(&host)
        .expect("gallery host must survive a sibling change") as *const Tree;
    assert_eq!(before, after);
}

#[test]
fn entering_select_mode_view_diff_does_not_panic() {
    let mut h = Harness::new(200);
    let first = ui::view(&h.app);
    let mut tree = Tree::new(&first);
    drop(first);
    h.app.selection.select_mode = true;
    h.app.selection.selected.insert(0);
    let mut second = ui::view(&h.app);
    tree.diff(&mut second);
}

#[test]
fn favouriting_in_recents_preserves_scroll_and_shows_heart_only_in_recents() {
    let mut h = Harness::new(200);
    h.scroll_to(4000.0);
    let before = h.scroll_y();
    let index = h
        .app
        .gallery
        .layout
        .items_in(before, h.app.gallery.viewport_h)
        .start;
    let path = h.app.library.items[index].path.clone();
    h.dispatch(Message::ToggleFavourite(index));
    assert!(h.app.is_favourite(&path));
    assert_eq!(h.scroll_y(), before);
    assert_eq!(h.app.library.items.len(), 200);
    assert!(h.app.shows_favourite_heart(index));

    let _ = h.app.show_tab(Tab::Favourites);
    let fav_index = h
        .app
        .library
        .items
        .iter()
        .position(|item| item.path == path)
        .unwrap();
    assert!(!h.app.shows_favourite_heart(fav_index));
}

#[test]
fn favourites_tab_filters_items_and_removal_preserves_scroll() {
    let mut h = Harness::new(200);
    let paths: Vec<PathBuf> = h
        .app
        .library
        .all
        .iter()
        .step_by(2)
        .take(80)
        .map(|item| item.path.clone())
        .collect();
    h.app.config.favourites = paths;
    let _ = h.app.show_tab(Tab::Favourites);
    assert_eq!(h.app.library.items.len(), 80);
    h.confirm_scroll(0.0);
    h.scroll_to(500.0);
    let before = h.scroll_y();
    let index = h
        .app
        .gallery
        .layout
        .items_in(before, h.app.gallery.viewport_h)
        .start;
    let path = h.app.library.items[index].path.clone();
    h.dispatch(Message::ToggleFavourite(index));
    assert!(!h.app.is_favourite(&path));
    assert_eq!(h.app.library.items.len(), 79);
    assert_eq!(h.scroll_y(), before);
}

#[test]
fn startup_scroll_honors_start_setting() {
    let mut h = Harness::new(200);
    h.app.gallery.startup_pending = false;
    let startup = h.app.config.startup;
    assert_eq!(startup, StartPosition::Recent);
    h.dispatch(Message::StartupScroll);
    let max_y = (h.app.gallery.layout.total() - h.app.gallery.viewport_h).max(0.0);
    assert_eq!(h.scroll_y(), max_y);
    assert!(h.app.gallery.scroll_restore.is_some());
}

#[test]
fn settings_open_copies_config_and_cancel_discards_draft() {
    let mut h = Harness::new(10);
    h.app.config.gap = 14;
    h.dispatch(Message::OpenSettings);
    assert!(h.app.settings.open);
    assert_eq!(h.app.settings.draft.gap, 14);
    h.app.settings.draft.gap = 99;
    h.dispatch(Message::CloseSettings);
    assert!(!h.app.settings.open);
    assert_eq!(h.app.config.gap, 14);
    h.dispatch(Message::OpenSettings);
    assert_eq!(h.app.settings.draft.gap, 14);
}

#[test]
fn dialogs_are_mutually_exclusive_and_close_independently() {
    use crate::ui::timestamp::Dialog as TimestampDialog;
    let mut h = Harness::new(10);
    let wall = h.app.library.items[0].wall;
    h.dispatch(Message::AskDeleteSelected);
    assert!(!h.app.dialog.delete_selected());
    // With a real selection, the delete confirmation owns the dialog slot.
    h.app.selection.selected.insert(0);
    h.dispatch(Message::AskDeleteSelected);
    assert!(h.app.dialog.delete_selected());
    h.dispatch(Message::CancelDelete);
    assert!(matches!(h.app.dialog, DialogState::None));
    // Opening another dialog replaces the previous one.
    h.app.set_timestamp(TimestampDialog::from_wall(wall, 1));
    assert!(h.app.dialog.timestamp().is_some());
    h.app.set_delete_one(0);
    assert!(h.app.dialog.timestamp().is_none());
    assert_eq!(h.app.dialog.delete_one(), Some(0));
    // Closing a different dialog kind leaves the current one intact.
    h.app.close_pin();
    h.app.close_dupes();
    assert_eq!(h.app.dialog.delete_one(), Some(0));
    h.app.close_delete_one();
    assert!(matches!(h.app.dialog, DialogState::None));
}
