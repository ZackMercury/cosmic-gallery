//! PIN prompt: set or change the PIN, or unlock a censored file.

use crate::message::Message;
use crate::pin::{Dialog, Step, Unlock};
use cosmic::iced::Length;
use cosmic::widget::{self, button, dialog, text_input};
use cosmic::Element;

/// Id of the first PIN field. The app focuses it when the dialog opens, so a
/// PIN can be typed without clicking the field first.
pub const INPUT_ID: &str = "pin-entry";

pub fn view(d: &Dialog) -> Element<'_, Message> {
    let (title, body, primary, two_fields): (&str, &str, &str, bool) = match &d.step {
        Step::SetNew => (
            "Set PIN",
            "Choose a PIN of 4 to 12 digits. It unlocks private files.",
            "Save",
            true,
        ),
        Step::ChangeVerify => ("Change PIN", "Enter the current PIN.", "Continue", false),
        Step::ChangeNew => (
            "Change PIN",
            "Choose the new PIN, 4 to 12 digits.",
            "Save",
            true,
        ),
        Step::Unlock(Unlock::Open(_)) => (
            "Private file",
            "Enter the PIN to open this file.",
            "Unlock",
            false,
        ),
        Step::Unlock(Unlock::OpenWith(_)) => (
            "Private file",
            "Enter the PIN to open this file with another app.",
            "Unlock",
            false,
        ),
        Step::Unlock(Unlock::Copy { .. }) => (
            "Private file",
            "Enter the PIN to copy this file.",
            "Unlock",
            false,
        ),
        Step::Unlock(Unlock::Tab) => (
            "Private",
            "Enter the PIN to open the Private tab.",
            "Unlock",
            false,
        ),
        Step::Unlock(Unlock::Uncensor(_)) => (
            "Unmark private",
            "Enter the PIN to show this file normally.",
            "Unmark private",
            false,
        ),
    };

    let mut fields: Vec<Element<'_, Message>> =
        vec![
            text_input::secure_input("PIN", d.entry.as_str(), None, true)
                .id(cosmic::widget::Id::new(INPUT_ID))
                .on_input(Message::PinInput)
                .on_submit(|_| Message::PinSubmit)
                .width(Length::Fixed(220.0))
                .into(),
        ];
    if two_fields {
        fields.push(
            text_input::secure_input("Repeat PIN", d.confirm.as_str(), None, true)
                .on_input(Message::PinInputConfirm)
                .on_submit(|_| Message::PinSubmit)
                .width(Length::Fixed(220.0))
                .into(),
        );
    }
    if let Some(error) = &d.error {
        fields.push(widget::text::body(error.clone()).into());
    }

    dialog::dialog()
        .title(title)
        .body(body)
        .control(widget::column::with_children(fields).spacing(8.0))
        .primary_action(button::suggested(primary).on_press(Message::PinSubmit))
        .secondary_action(button::standard("Cancel").on_press(Message::PinCancel))
        .into()
}
