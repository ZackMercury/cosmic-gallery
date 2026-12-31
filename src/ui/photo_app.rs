//! Picker for the app that opens photos, and the per-tile "Open with" dialog.
//! Both list the apps as buttons with their icons, plus a last row to choose any
//! executable on disk (an AppImage or a portable app).

use crate::apps::App;
use crate::message::Message;
use cosmic::iced::alignment::Vertical;
use cosmic::iced::widget::scrollable::{Direction, Scrollbar};
use cosmic::iced::{ContentFit, Length};
use cosmic::widget::{self, button, dialog, icon};
use cosmic::Element;

/// Height of one app row in the list.
const ROW_H: f32 = 44.0;
/// Side of an app icon in the list.
const ICON_SIZE: u16 = 28;
/// The app list scrolls inside this height, so a long list fits the window.
const LIST_MAX_H: f32 = 330.0;
/// Side of the list's scrollbar. It sits in a strip of its own beside the rows.
const SCROLLBAR_W: f32 = 6.0;
/// Gap between the rows and the scrollbar strip.
const SCROLLBAR_GAP: f32 = 10.0;

/// Shown the first time a photo is opened, and again only when the saved app is
/// no longer installed.
pub fn view(apps: &[App]) -> Element<'_, Message> {
    picker(
        "Open photos with",
        "Choose the app to open photos with. You can change it later in Settings.".to_string(),
        apps,
        Message::PickPhotoApp,
        Message::PhotoPickerChooseApp,
        Message::CancelPhotoPicker,
        "No installed app can open photos.",
    )
}

/// Shown by the tile menu's "Open with": the choice opens this one file and does
/// not change the saved default.
pub fn open_with_view<'a>(apps: &'a [App], file_name: &str) -> Element<'a, Message> {
    picker(
        "Open with",
        format!("Choose an app to open “{file_name}” with."),
        apps,
        Message::OpenWithPick,
        Message::OpenWithChooseApp,
        Message::OpenWithCancel,
        "No installed app can open this file.",
    )
}

/// The dialog shared by both pickers: a scrollable list of app rows, ending with
/// the row that picks any executable from disk.
fn picker<'a>(
    title: &'a str,
    body: String,
    apps: &'a [App],
    pick: fn(usize) -> Message,
    choose_other: Message,
    cancel: Message,
    empty: &'static str,
) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if apps.is_empty() {
        rows.push(widget::text::body(empty).into());
    } else {
        rows.extend(
            apps.iter()
                .enumerate()
                .map(|(i, app)| app_button(app.name.clone(), app_icon(app), pick(i))),
        );
    }
    rows.push(app_button(
        "Choose another app…".to_string(),
        generic_icon(),
        choose_other,
    ));
    let scrollbar = Scrollbar::new()
        .width(SCROLLBAR_W)
        .scroller_width(SCROLLBAR_W)
        .margin(2.0)
        .padding(4.0)
        // Embedded: the scrollbar reserves its own strip beside the rows rather
        // than floating over their right edge.
        .spacing(SCROLLBAR_GAP);
    let list = widget::container(
        widget::scrollable(widget::column::with_children(rows).spacing(6.0))
            .direction(Direction::Vertical(scrollbar))
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .max_height(LIST_MAX_H);
    dialog::dialog()
        .title(title)
        .body(body)
        .control(list)
        .tertiary_action(button::text("Cancel").on_press(cancel))
        .into()
}

/// A full-width dialog button with the app icon and name. The content fills the
/// button and is centered vertically, so the icon sits mid-height beside the name.
fn app_button(name: String, icon: icon::Handle, on_press: Message) -> Element<'static, Message> {
    let content = widget::row::with_children(vec![
        icon::icon(icon)
            .size(ICON_SIZE)
            .content_fit(ContentFit::Contain)
            .into(),
        widget::text::body(name).into(),
    ])
    .spacing(14.0)
    .align_y(Vertical::Center)
    .width(Length::Fill)
    .height(Length::Fill);
    button::custom(content)
        .on_press(on_press)
        .width(Length::Fill)
        .height(Length::Fixed(ROW_H))
        .padding([0.0, 14.0])
        .into()
}

/// The app's icon: the desktop entry's `Icon=` value (a theme icon name or an
/// absolute file path), else the generic executable icon.
fn app_icon(app: &App) -> icon::Handle {
    if let Some(value) = app.icon.as_deref().filter(|v| !v.is_empty()) {
        let path = std::path::Path::new(value);
        if path.is_absolute() {
            if path.is_file() {
                return icon::from_path(path.to_path_buf());
            }
        } else {
            let named = icon::from_name(value);
            if named.clone().path().is_some() {
                return named.handle();
            }
        }
    }
    generic_icon()
}

/// A generic executable icon: for the "Choose another app…" row, and for apps
/// whose desktop entry names an icon that is not installed.
fn generic_icon() -> icon::Handle {
    icon::from_name("application-x-executable").handle()
}
