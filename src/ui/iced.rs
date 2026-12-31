//! UI-toolkit adapter for libcosmic/iced.
//!
//! All widget-tree identity rules live here so feature views stay declarative:
//! - iced diffs stateful widgets by tree position unless a widget carries an
//!   explicit `Id` from `widget::id_container` (plain `container().id()` is
//!   transparent and does not key the subtree).
//! - Conditional siblings must keep a non-void placeholder: a child of
//!   `Length::Fixed(0.0)` is dropped by `Column`/`Row::push`, which shifts
//!   every following sibling's index and resets scroll state.
//! - Keeping these helpers in one module also isolates the toolkit should a
//!   non-libcosmic or cross-platform frontend be added later.

use crate::message::Message;
use cosmic::iced::Length;
use cosmic::widget::{self, Id};
use cosmic::Element;

pub const GALLERY_HOST: &str = "gallery-host";
pub const MAIN_CONTENT: &str = "main-content";
const PLACEHOLDER_PX: f32 = 0.001;

/// A vertical slot that always occupies a tree position, even when empty.
pub fn vertical_slot<'a>(child: Option<Element<'a, Message>>) -> Element<'a, Message> {
    match child {
        Some(child) => child,
        None => widget::space::vertical()
            .height(Length::Fixed(PLACEHOLDER_PX))
            .into(),
    }
}

/// A horizontal slot that always occupies a tree position, even when empty.
pub fn horizontal_slot<'a>(child: Option<Element<'a, Message>>) -> Element<'a, Message> {
    match child {
        Some(child) => child,
        None => widget::space::horizontal()
            .width(Length::Fixed(PLACEHOLDER_PX))
            .into(),
    }
}

/// Wraps a subtree in an explicit widget-tree key so sibling changes above it
/// cannot steal its state (e.g. scroll offset).
pub fn keyed_host<'a>(id: &'static str, child: Element<'a, Message>) -> Element<'a, Message> {
    widget::id_container(child, Id::new(id)).into()
}
