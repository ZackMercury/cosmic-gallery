//! Menu, header, gallery grid, and settings dialog.

pub mod context;
pub mod duplicates;
pub mod gallery;
pub mod iced;
pub mod map;
pub mod menu;
pub mod photo_app;
pub mod pin;
pub mod search;
pub mod settings;
pub mod timestamp;

use crate::app::App;
use crate::config::{SortOrder, StartPosition};
use crate::labeling;
use crate::message::Message;
use cosmic::iced::Length;
use cosmic::widget::toaster::toaster;
use cosmic::widget::{self, button, icon};
use cosmic::Element;

pub fn header_start<'a>(show_search: bool, sidebar_open: bool) -> Vec<Element<'a, Message>> {
    if !show_search {
        return Vec::new();
    }
    vec![button::icon(icon::from_name("system-search-symbolic"))
        .padding([8, 16])
        .class(cosmic::theme::Button::HeaderBar)
        .selected(sidebar_open)
        .on_press(Message::ToggleSearchSidebar)
        .into()]
}

/// The header's only control: the three-dot menu (Settings, sort order).
pub fn header_end<'a>(sort: SortOrder, startup: StartPosition) -> Vec<Element<'a, Message>> {
    vec![menu::menu_bar(sort, startup)]
}

pub fn view(app: &App) -> Element<'_, Message> {
    let body = if app.scanning {
        scanning_state(app)
    } else if app.active_tab == crate::app::Tab::Map {
        map::view(&app.map.state, &app.map.geo_progress, &app.map.tiles)
    } else if app.library.items.is_empty() {
        empty_state(app)
    } else {
        let mut notices: Vec<Element<'_, Message>> = Vec::new();
        let progress = &app.library.thumb_progress;
        if progress.running.load(std::sync::atomic::Ordering::Relaxed) {
            let done = progress.done.load(std::sync::atomic::Ordering::Relaxed);
            let total = progress.total.load(std::sync::atomic::Ordering::Relaxed);
            notices.push(text_notice(format!(
                "Caching thumbnails: {done} of {total}"
            )));
        } else if app.library.uncached > 0 {
            notices.push(text_notice(format!(
                "{} files don't have thumbnails cached yet. Go to settings to cache them.",
                app.library.uncached
            )));
        }
        if app.library.duplicate_count > 0 {
            notices.push(duplicates_notice(app.library.duplicate_count));
        }
        if app.library.copy_scan.extra_copies() > 0 {
            notices.push(copies_notice(app.library.copy_scan.extra_copies()));
        }
        // Keep the gallery at a fixed child index. Iced's tree diff matches
        // state by position; adding a notice directly before the gallery
        // would hand the gallery's scrollable state to the notice and reset
        // the scroll offset to 0. All notices live in one slot above it.
        let notice_body =
            (!notices.is_empty()).then(|| widget::column::with_children(notices).into());
        let notice_slot = iced::vertical_slot(notice_body);
        let mut parts: Vec<Element<'_, Message>> = vec![
            notice_slot,
            iced::keyed_host(iced::GALLERY_HOST, gallery::view(app)),
        ];
        if app.selection.select_mode {
            parts.push(selection_bar(app));
        }
        widget::column::with_children(parts)
            .height(Length::Fill)
            .into()
    };

    // Keep the widget tree shape stable across sidebar, progress-bar and tab
    // changes: the gallery scrollable must never be recreated by a sibling
    // appearing or disappearing, or its scroll offset would reset to the top.
    let progress_slot = iced::vertical_slot(label_progress_bar(app));
    let main: Element<'_, Message> = widget::column::with_children(vec![progress_slot, body])
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    let sidebar = iced::horizontal_slot(
        (app.search.open && app.search_available()).then(|| crate::ui::search::view(app)),
    );
    let content: Element<'_, Message> =
        widget::row::with_children(vec![sidebar, iced::keyed_host(iced::MAIN_CONTENT, main)])
            .width(Length::Fill)
            .height(Length::Fill)
            .into();

    toaster(
        &app.toasts,
        widget::column![content]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .into()
}

/// Top progress banner shown only while labeling is running or paused.
fn label_progress_bar(app: &App) -> Option<Element<'_, Message>> {
    let state = app.labeling.label.state();
    if !labeling::is_active(state) {
        return None;
    }
    let done = app
        .labeling
        .label
        .done
        .load(std::sync::atomic::Ordering::Relaxed);
    let total = app
        .labeling
        .label
        .total
        .load(std::sync::atomic::Ordering::Relaxed);
    let current = app.labeling.label.current();
    let fraction = labeling::progress_fraction(&app.labeling.label);
    let prefix = if state == crate::config::LabelRunState::Paused {
        "Paused labeling"
    } else {
        "Labeling media"
    };
    let mut line = if total == 0 {
        format!("{prefix}: preparing…")
    } else {
        format!(
            "{prefix}: {done} of {total} ({}%)",
            (fraction * 100.0).round() as u32
        )
    };
    if !current.is_empty() {
        line.push_str(" — ");
        line.push_str(&current);
    }
    let bar = widget::progress_bar::determinate_linear(fraction)
        .width(Length::Fill)
        .girth(Length::Fixed(6.0));
    Some(
        widget::container(
            widget::column::with_children(vec![widget::text::body(line).into(), bar.into()])
                .spacing(6.0),
        )
        .padding(12)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into(),
    )
}

/// Bottom bar shown in select mode: the selection count and the bulk actions.
/// The actions appear once at least one item is selected; Cancel is always there.
fn selection_bar(app: &App) -> Element<'_, Message> {
    let count = app.selection.selected.len();
    let summary = match count {
        0 => "Select photos".to_string(),
        1 => "1 selected".to_string(),
        n => format!("{n} selected"),
    };
    let mut items: Vec<Element<'_, Message>> = vec![
        widget::text::body(summary).into(),
        widget::space::horizontal().width(Length::Fill).into(),
    ];
    if count > 0 {
        items.push(
            button::standard("Change timestamp to…")
                .on_press(Message::OpenTimestampDialog)
                .into(),
        );
        items.push(
            button::standard("Delete…")
                .on_press(Message::AskDeleteSelected)
                .into(),
        );
    }
    items.push(
        button::standard("Cancel")
            .on_press(Message::ExitSelectMode)
            .into(),
    );
    widget::container(
        widget::row::with_children(items)
            .spacing(8.0)
            .align_y(cosmic::iced::alignment::Vertical::Center),
    )
    .padding([10.0, 16.0])
    .width(Length::Fill)
    .class(cosmic::theme::Container::Card)
    .into()
}

/// Shown while the media folders are being scanned, with live counters.
fn scanning_state(app: &App) -> Element<'_, Message> {
    let total = app
        .scan_progress
        .total
        .load(std::sync::atomic::Ordering::Relaxed);
    let done = app
        .scan_progress
        .done
        .load(std::sync::atomic::Ordering::Relaxed);
    let status = if total == 0 {
        "Listing files…".to_string()
    } else {
        format!("Reading capture dates: {done} of {total}")
    };
    widget::column![
        widget::space::vertical().height(Length::Fixed(40.0)),
        widget::text::title3("COSMIC Gallery"),
        widget::space::vertical().height(Length::Fixed(8.0)),
        widget::text::caption(status),
    ]
    .width(Length::Fill)
    .align_x(cosmic::iced::Alignment::Center)
    .into()
}

fn empty_state(app: &App) -> Element<'_, Message> {
    let query = app.search.query.trim();
    if !query.is_empty() {
        let body = if app.search.labeled_count == 0 {
            "No media has been labeled yet. Label your media in Settings → Search to enable tag search."
                .to_string()
        } else {
            format!(
                "No labeled media matches “{query}”. {} of {} media are labeled.",
                app.search.labeled_count, app.search.total_count
            )
        };
        return widget::column![
            widget::space::vertical().height(Length::Fixed(40.0)),
            widget::text::title3("No matching media"),
            widget::space::vertical().height(Length::Fixed(8.0)),
            widget::text::body(body),
            widget::space::vertical().height(Length::Fixed(12.0)),
            button::standard("Clear search").on_press(Message::SearchQuery(String::new())),
        ]
        .width(Length::Fill)
        .align_x(cosmic::iced::Alignment::Center)
        .into();
    }

    if app.active_tab == crate::app::Tab::Favourites {
        return widget::column![
            widget::space::vertical().height(Length::Fixed(40.0)),
            widget::text::title3("Favourites"),
            widget::space::vertical().height(Length::Fixed(8.0)),
            widget::text::body(
                "No favourites yet. Right-click a photo and choose Add to Favourites."
            ),
        ]
        .width(Length::Fill)
        .align_x(cosmic::iced::Alignment::Center)
        .into();
    }

    let location_text = if app.config.media_locations.is_empty() {
        "No media folders set.".to_string()
    } else {
        "No media found in the chosen folders.".to_string()
    };

    let choose_button: Element<'_, Message> = button::suggested("Choose media folders…")
        .on_press(Message::OpenSettings)
        .into();

    widget::column![
        widget::space::vertical().height(Length::Fixed(40.0)),
        widget::text::title3("COSMIC Gallery"),
        widget::space::vertical().height(Length::Fixed(8.0)),
        widget::text::body(location_text),
        widget::space::vertical().height(Length::Fixed(12.0)),
        choose_button,
    ]
    .width(Length::Fill)
    .align_x(cosmic::iced::Alignment::Center)
    .into()
}

/// Banner shown above the grid while the library has iPhone aspect-ratio duplicates.
fn duplicates_notice<'a>(count: usize) -> Element<'a, Message> {
    widget::container(widget::text::body(format!(
        "Found {count} iPhone aspect ratio duplicates. Go to settings to hide or remove them."
    )))
    .padding(12)
    .width(Length::Fill)
    .class(cosmic::theme::Container::Card)
    .into()
}

/// Banner shown above the grid while the library has duplicate copies.
fn copies_notice<'a>(count: usize) -> Element<'a, Message> {
    widget::container(widget::text::body(format!(
        "Found {count} duplicate copies. Go to settings to hide or remove them."
    )))
    .padding(12)
    .width(Length::Fill)
    .class(cosmic::theme::Container::Card)
    .into()
}

/// Banner shown above the grid with a single line of text.
fn text_notice<'a>(text: String) -> Element<'a, Message> {
    widget::container(widget::text::body(text))
        .padding(12)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into()
}
