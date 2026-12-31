//! Tile context menu (a popup the gallery draws itself) and the delete dialog.

use crate::message::Message;
use cosmic::iced::Length;
use cosmic::widget::{self, button, dialog};
use cosmic::Element;

/// Popup size in logical pixels: a 4 px frame around seven equal items.
pub const MENU_W: f32 = 220.0;
const FRAME: f32 = 4.0;
const GAP: f32 = 2.0;
const ITEM_H: f32 = 32.0;
const ITEMS: f32 = 7.0;
pub const MENU_H: f32 = 2.0 * FRAME + ITEMS * ITEM_H + (ITEMS - 1.0) * GAP;
/// Every item is exactly this size. Fixed sizes, because `Fill` left gaps.
const ITEM_W: f32 = MENU_W - 2.0 * FRAME;

/// Popup content: Open with, Show in folder, the two copies, Favourites,
/// Censor or Uncensor, then Delete.
pub fn menu_content(
    index: usize,
    is_video: bool,
    censored: bool,
    favourite: bool,
) -> Element<'static, Message> {
    let file_label = if is_video {
        "Copy as H.264 MP4 file"
    } else {
        "Copy as JPEG file"
    };
    // One entry, switching between Add to Favourites and Remove from Favourites.
    let favourite_item = if favourite {
        item("Remove from Favourites", Message::ToggleFavourite(index))
    } else {
        item("Add to Favourites", Message::ToggleFavourite(index))
    };
    // One entry, switching between Mark private and Unmark private. Unmark asks for the PIN.
    let censor_item = if censored {
        item("Unmark private", Message::AskUncensor(index))
    } else {
        item("Mark private", Message::CensorItem(index))
    };
    let items: Vec<Element<'static, Message>> = vec![
        item("Open with…", Message::OpenWith(index)),
        item("Show in folder", Message::ShowInFolder(index)),
        item(file_label, Message::CopyAsFile(index)),
        item("Copy for chat", Message::CopyForChat(index)),
        favourite_item,
        censor_item,
        item("Delete…", Message::AskDelete(index)),
    ];
    widget::container(
        widget::column::with_children(items)
            .spacing(GAP)
            .width(Length::Fixed(ITEM_W))
            .height(Length::Fixed(ITEMS * ITEM_H + (ITEMS - 1.0) * GAP)),
    )
    .padding(FRAME)
    .width(Length::Fixed(MENU_W))
    .height(Length::Fixed(MENU_H))
    .class(cosmic::theme::Container::Dropdown)
    .into()
}

fn item(label: &'static str, on_press: Message) -> Element<'static, Message> {
    button::text(label)
        .on_press(on_press)
        .class(cosmic::theme::Button::MenuItem)
        .width(Length::Fixed(ITEM_W))
        .height(Length::Fixed(ITEM_H))
        .into()
}

/// Confirmation before a file is moved to the Trash.
pub fn delete_dialog<'a>(name: String) -> Element<'a, Message> {
    dialog::dialog()
        .title("Delete this file?")
        .body(format!("“{name}” will be moved to the Trash."))
        .primary_action(button::destructive("Move to Trash").on_press(Message::ConfirmDelete))
        .secondary_action(button::standard("Cancel").on_press(Message::CancelDelete))
        .into()
}

/// Confirmation before every selected file is moved to the Trash.
pub fn delete_selected_dialog<'a>(count: usize) -> Element<'a, Message> {
    let (title, body) = match count {
        1 => (
            "Delete this file?".to_string(),
            "The selected file will be moved to the Trash.".to_string(),
        ),
        n => (
            format!("Delete these {n} files?"),
            format!("The {n} selected files will be moved to the Trash."),
        ),
    };
    dialog::dialog()
        .title(title)
        .body(body)
        .primary_action(
            button::destructive("Move to Trash").on_press(Message::ConfirmDeleteSelected),
        )
        .secondary_action(button::standard("Cancel").on_press(Message::CancelDelete))
        .into()
}
