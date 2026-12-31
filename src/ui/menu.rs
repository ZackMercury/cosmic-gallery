//! Header menu (three dots): Settings, and the sort order.

use crate::config::{SortOrder, StartPosition};
use crate::message::Message;
use cosmic::widget::menu::action::MenuAction;
use cosmic::widget::menu::key_bind::KeyBind;
use cosmic::widget::menu::{self, ItemHeight, ItemWidth};
use cosmic::widget::{button, icon, RcElementWrapper};
use cosmic::Element;
use std::collections::HashMap;

/// Actions in the header menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Settings,
    Sort(SortOrder),
    Startup(StartPosition),
}

impl MenuAction for Action {
    type Message = Message;

    fn message(&self) -> Message {
        match self {
            Action::Settings => Message::OpenSettings,
            Action::Sort(order) => Message::SetSort(*order),
            Action::Startup(position) => Message::SetStartup(*position),
        }
    }
}

/// The three-dot menu. The sort options are checkable; the current one is ticked.
pub fn menu_bar<'a>(sort: SortOrder, startup: StartPosition) -> Element<'a, Message> {
    // No keyboard shortcuts yet.
    let key_binds: HashMap<KeyBind, Action> = HashMap::new();
    let trigger = button::icon(icon::from_name("view-more-symbolic"))
        .padding([4, 12])
        .class(cosmic::theme::Button::MenuRoot);
    menu::bar(vec![menu::Tree::with_children(
        RcElementWrapper::new(Element::from(trigger)),
        menu::items(
            &key_binds,
            vec![
                menu::Item::Button("Settings", None, Action::Settings),
                menu::Item::Divider,
                menu::Item::Folder(
                    "Sort",
                    vec![
                        menu::Item::CheckBox(
                            "Ascending",
                            None,
                            sort == SortOrder::Ascending,
                            Action::Sort(SortOrder::Ascending),
                        ),
                        menu::Item::CheckBox(
                            "Descending",
                            None,
                            sort == SortOrder::Descending,
                            Action::Sort(SortOrder::Descending),
                        ),
                    ],
                ),
                menu::Item::Folder(
                    "Startup position",
                    vec![
                        menu::Item::CheckBox(
                            "Oldest",
                            None,
                            startup == StartPosition::Oldest,
                            Action::Startup(StartPosition::Oldest),
                        ),
                        menu::Item::CheckBox(
                            "Recent",
                            None,
                            startup == StartPosition::Recent,
                            Action::Startup(StartPosition::Recent),
                        ),
                    ],
                ),
            ],
        ),
    )])
    .item_height(ItemHeight::Dynamic(40))
    .item_width(ItemWidth::Uniform(200))
    .spacing(4.0)
    .into()
}
