//! Virtual gallery: month headings and rows of square tiles.
//!
//! Only the entries intersecting the viewport become widgets. Two spacers,
//! one above and one below, stand in for the rest, so the scrollbar still
//! spans the whole library. Tile content comes from the in-memory handles;
//! `App::refresh_loads` fills those as the user scrolls.

use crate::app::App;
use crate::layout::{Entry, HEADER_H};
use crate::media;
use crate::message::Message;
use cosmic::iced::widget::scrollable::Viewport;
use cosmic::iced::{alignment, ContentFit, Length};
use cosmic::widget::{self, container, icon, image, mouse_area, scrollable, text, tooltip, Id};
use cosmic::Element;

/// Keys for the two spacers. Entry keys are `index + 1`, so these never collide.
const TOP_KEY: usize = 0;
const BOTTOM_KEY: usize = usize::MAX;

/// Id of the gallery's scrollable. Used to reset the scroll position after a scan.
pub fn scroll_id() -> Id {
    Id::new("gallery")
}

pub fn view(app: &App) -> Element<'_, Message> {
    let layout = &app.gallery.layout;
    // Render the viewport plus one viewport above and below it, so previews
    // are already on screen before the user scrolls into them. Everything
    // else stays out of the widget tree; the spacers keep the scrollbar at
    // the full library length.
    let entries = layout.entries_in(
        app.gallery.scroll_y - app.gallery.viewport_h,
        app.gallery.viewport_h * 3.0,
    );

    // Every child gets an id from its position in `layout.entries` (+1, so the
    // top spacer can take 0). iced matches widget state by id when one is set.
    // Without ids it matches by list index, so scrolling would hand a row's
    // state, including the tiles' context menus, to whichever row shifts in.
    let mut children: Vec<Element<'_, Message>> = Vec::with_capacity(entries.len() + 2);
    children.push(keyed_child(
        TOP_KEY,
        spacer(layout.top_spacer(entries.start)),
    ));
    for (offset, entry) in layout.entries[entries.clone()].iter().enumerate() {
        let key = entries.start + offset + 1;
        children.push(keyed_child(
            key,
            match entry {
                Entry::Header(label) => header(label),
                Entry::Row { start, end } => row(app, *start, *end),
            },
        ));
    }
    children.push(keyed_child(
        BOTTOM_KEY,
        spacer(layout.bottom_spacer(entries.end)),
    ));

    // The grid is a fixed block of whole tile columns, centred in the window.
    let grid_w = app.gallery.cols as f32 * app.gallery.tile as f32
        + app.gallery.cols.saturating_sub(1) as f32 * app.gallery.gap as f32;
    let content = widget::column::with_children(children).width(Length::Fixed(grid_w));
    let centered = container(content)
        .width(Length::Fill)
        .center_x(Length::Fill);
    let padded = container(centered).padding([0.0, 16.0]).width(Length::Fill);

    scrollable(padded)
        .id(scroll_id())
        .on_scroll(|vp: Viewport| Message::Scrolled {
            y: vp.absolute_offset().y,
            height: vp.bounds().height,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Wraps a virtual-list child. The container is deliberately not an
/// `id_container`: wrapping rows in an extra keyed tree node changed the
/// tile/tooltip tree enough to crash entering select mode. The scrollable
/// itself (the only state that matters for scroll position) is keyed at
/// `gallery-host` in `ui/mod.rs`.
fn keyed_child<'a>(key: usize, child: Element<'a, Message>) -> Element<'a, Message> {
    let _ = key;
    container(child).width(Length::Fill).into()
}

fn spacer<'a>(height: f64) -> Element<'a, Message> {
    widget::space::vertical()
        .height(Length::Fixed(height as f32))
        .into()
}

fn header<'a>(label: &str) -> Element<'a, Message> {
    container(text::heading(label.to_string()))
        .height(Length::Fixed(HEADER_H as f32))
        .align_y(alignment::Vertical::Bottom)
        .padding([0.0, 0.0, 8.0, 0.0])
        .into()
}

fn row<'a>(app: &'a App, start: usize, end: usize) -> Element<'a, Message> {
    let tiles: Vec<Element<'a, Message>> = (start..end).map(|i| tile(app, i)).collect();
    let tiles_row = widget::row::with_children(tiles).spacing(app.gallery.gap as f32);
    widget::column::with_children(vec![tiles_row.into(), spacer(app.gallery.gap)])
        .height(Length::Fixed((app.gallery.tile + app.gallery.gap) as f32))
        .into()
}

/// One square tile. Censored files show only their blurred preview. Other files
/// show full resolution when loaded, otherwise the preview, otherwise a placeholder.
fn tile<'a>(app: &'a App, index: usize) -> Element<'a, Message> {
    let censored = app.hides_index(index);
    let body: Element<'a, Message> = if censored {
        censored_body(app, index)
    } else {
        match app
            .gallery
            .full
            .get(&index)
            .or_else(|| app.gallery.tiny.get(&index))
        {
            Some(handle) => image(handle.clone())
                .width(Length::Fixed(app.gallery.tile as f32))
                .height(Length::Fixed(app.gallery.tile as f32))
                .content_fit(ContentFit::Cover)
                .into(),
            None => placeholder(app, index),
        }
    };
    let square: Element<'a, Message> = container(body)
        .width(Length::Fixed(app.gallery.tile as f32))
        .height(Length::Fixed(app.gallery.tile as f32))
        .clip(true)
        .into();
    // In select mode a checkbox sits on every tile, checked for selected items.
    // In Recents only, favourited files get a small heart badge; the Favourites
    // tab already consists only of favourites, so no heart is drawn there.
    let favourite = app.shows_favourite_heart(index);
    let content: Element<'a, Message> = if app.selection.select_mode || favourite {
        let mut layers: Vec<Element<'a, Message>> = vec![square];
        if app.selection.select_mode {
            layers.push(checkbox_overlay(app, index));
        }
        if favourite {
            layers.push(heart_overlay(app));
        }
        cosmic::iced::widget::stack(layers).into()
    } else {
        square
    };
    // While the menu is open, a tile press only closes it. It never opens the file.
    let press = if app.menu_popup.is_some() {
        Message::DismissMenu
    } else {
        Message::TilePressed(index)
    };
    let tile_el: Element<'a, Message> = mouse_area(content)
        .on_press(press)
        .on_release(Message::TileReleased(index))
        .on_right_release(Message::OpenMenu(index))
        .on_enter(Message::TileHover(index))
        .on_exit(Message::TileUnhover(index))
        .into();

    // Alt+hover tag tooltip. The wrapper always stays in the tree so its hover
    // state is already open when Alt is pressed; when Alt is up it is invisible
    // and zero-sized.
    let visible = app.gallery.alt_held;
    let tags = app.tags_for_item(&app.library.items[index]);
    let tip_element: Element<'a, Message> = if visible {
        let text = if tags.is_empty() {
            "No tags yet".to_string()
        } else {
            tags.join(", ")
        };
        widget::text::body(text).width(Length::Fixed(340.0)).into()
    } else {
        widget::space::vertical().height(Length::Fixed(0.0)).into()
    };
    let style = move |theme: &cosmic::Theme| {
        if !visible {
            return cosmic::iced::widget::container::Style {
                background: None,
                text_color: Some(cosmic::iced::Color::TRANSPARENT),
                ..Default::default()
            };
        }
        let cosmic_theme = theme.cosmic();
        cosmic::iced::widget::container::Style {
            background: Some(cosmic::iced::Background::Color(
                cosmic_theme.palette.neutral_2.into(),
            )),
            text_color: Some(cosmic_theme.on_bg_color().into()),
            border: cosmic::iced::Border {
                radius: cosmic_theme.corner_radii.radius_l.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    };
    tooltip::tooltip(tile_el, tip_element, tooltip::Position::FollowCursor)
        .padding(if visible { 10 } else { 0 })
        .gap(0)
        .style(style)
        .into()
}

/// Checkbox drawn over a tile in select mode. The checked state uses the
/// theme's accent colour (blue in the default COSMIC theme).
fn checkbox_overlay<'a>(app: &'a App, index: usize) -> Element<'a, Message> {
    let checkbox = widget::checkbox(app.selection.selected.contains(&index))
        .size(22.0)
        .on_toggle(move |_| Message::ToggleSelect(index));
    container(checkbox)
        .padding(8)
        .width(Length::Fixed(app.gallery.tile as f32))
        .height(Length::Fixed(app.gallery.tile as f32))
        .align_x(alignment::Horizontal::Left)
        .align_y(alignment::Vertical::Top)
        .into()
}

/// Small white heart badge shown at the top-right of a favourited tile in Recents.
fn heart_overlay<'a>(app: &'a App) -> Element<'a, Message> {
    let heart = icon::icon(icon::from_name("emblem-favorite-symbolic").handle())
        .size(18)
        .class(cosmic::theme::Svg::custom(|_| {
            cosmic::iced::widget::svg::Style {
                color: Some(cosmic::iced::Color::WHITE),
            }
        }));
    let badge = widget::container(heart)
        .padding(5)
        .class(cosmic::theme::Container::Card);
    container(badge)
        .padding(8)
        .width(Length::Fixed(app.gallery.tile as f32))
        .height(Length::Fixed(app.gallery.tile as f32))
        .align_x(alignment::Horizontal::Right)
        .align_y(alignment::Vertical::Top)
        .into()
}

/// A censored tile: the 4×4 blurred preview, stretched to the tile. Until it is
/// ready, the placeholder card.
fn censored_body<'a>(app: &'a App, index: usize) -> Element<'a, Message> {
    match app
        .library
        .items
        .get(index)
        .and_then(|item| app.blurred.get(&item.path))
    {
        Some(handle) => image(handle.clone())
            .width(Length::Fixed(app.gallery.tile as f32))
            .height(Length::Fixed(app.gallery.tile as f32))
            .content_fit(ContentFit::Cover)
            .into(),
        None => placeholder(app, index),
    }
}

/// Card shown while a tile loads. Undecodable files show their extension.
fn placeholder<'a>(app: &'a App, index: usize) -> Element<'a, Message> {
    let label: Element<'a, Message> = if app.gallery.failed.contains(&index) {
        let ext = media::extension(&app.library.items[index].path).to_uppercase();
        text::caption(ext).into()
    } else {
        widget::space::vertical().height(Length::Fixed(0.0)).into()
    };
    container(label)
        .width(Length::Fixed(app.gallery.tile as f32))
        .height(Length::Fixed(app.gallery.tile as f32))
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into()
}
