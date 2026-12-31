//! Modal for iPhone duplicates: prioritize the full-resolution or the cropped copy.

use crate::duplicates::{CopyKeep, Keep};
use crate::message::Message;
use cosmic::widget::{button, dialog};
use cosmic::Element;

/// `pairs` is the number of duplicate pairs in the library. With none, both
/// choices are disabled.
pub fn view<'a>(pairs: usize) -> Element<'a, Message> {
    let body = if pairs == 0 {
        "No iPhone duplicate pairs were found in the library.".to_string()
    } else {
        format!(
            "Found {pairs} pairs: an original IMG_#### and its cropped copy IMG_E#### in the same folder. \
             Prioritizing one moves the other to the Trash, but only for pairs where both files exist. \
             Files without a partner are never touched."
        )
    };
    let enabled = pairs > 0;
    dialog::dialog()
        .title("Remove iPhone duplicates")
        .body(body)
        .primary_action(
            button::suggested("Prioritize full resolution")
                .on_press_maybe(enabled.then_some(Message::ResolveDuplicates(Keep::Full))),
        )
        .secondary_action(
            button::standard("Prioritize cropped")
                .on_press_maybe(enabled.then_some(Message::ResolveDuplicates(Keep::Cropped))),
        )
        .tertiary_action(button::text("Cancel").on_press(Message::CancelDuplicates))
        .into()
}

/// Modal for identical copies in different folders: keep the copy in the larger
/// or the smaller folder.
pub fn copies_view<'a>(groups: usize, extra: usize) -> Element<'a, Message> {
    let body = if extra == 0 {
        "No duplicate copies were found in the library.".to_string()
    } else {
        format!(
            "Found {groups} files with identical content in more than one folder ({extra} extra copies). \
             Each group keeps one copy and moves the rest to the Trash. Choose which folder's copy to keep: \
             the folder with more media files, or the one with fewer."
        )
    };
    let enabled = extra > 0;
    dialog::dialog()
        .title("Remove duplicate copies")
        .body(body)
        .primary_action(
            button::suggested("Keep copy in larger folder")
                .on_press_maybe(enabled.then_some(Message::ResolveCopies(CopyKeep::Larger))),
        )
        .secondary_action(
            button::standard("Keep copy in smaller folder")
                .on_press_maybe(enabled.then_some(Message::ResolveCopies(CopyKeep::Smaller))),
        )
        .tertiary_action(button::text("Cancel").on_press(Message::CancelCopies))
        .into()
}
