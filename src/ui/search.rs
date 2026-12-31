//! Left search sidebar, laid out beside the gallery so it squishes the viewport.

use crate::app::{App, SIDEBAR_W};
use crate::message::Message;
use cosmic::iced::alignment::Vertical;
use cosmic::iced::Length;
use cosmic::widget::{self, button, icon, text_input};
use cosmic::Element;

pub fn view(app: &App) -> Element<'_, Message> {
    let input: Element<'_, Message> =
        text_input::search_input("Search your media", app.search.query.as_str())
            .on_input(Message::SearchQuery)
            .width(Length::Fill)
            .into();

    let query = app.search.query.trim();
    let status = if query.is_empty() {
        if app.search.total_count == 0 {
            "No media in the current view yet.".to_string()
        } else {
            format!(
                "{} of {} media are labeled. Type to filter the gallery by tags.",
                app.search.labeled_count, app.search.total_count
            )
        }
    } else {
        format!(
            "Showing {} of {} media matching “{}”.",
            app.search.match_count, app.search.total_count, query
        )
    };
    let hint = if app.search.labeled_count == 0 {
        "Label your media in Settings → Search to generate tags."
    } else {
        "Tags are generated locally by your selected search engine."
    };

    let close = button::icon(icon::from_name("window-close-symbolic"))
        .padding([4, 8])
        .class(cosmic::theme::Button::HeaderBar)
        .on_press(Message::CloseSearchSidebar);

    let header: Element<'_, Message> = widget::row::with_children(vec![
        widget::text::title4("Search").into(),
        widget::space::horizontal().width(Length::Fill).into(),
        close.into(),
    ])
    .spacing(8.0)
    .align_y(Vertical::Center)
    .into();

    let body: Element<'_, Message> = widget::column::with_children(vec![
        header,
        input,
        widget::text::body(status).into(),
        widget::text::caption(hint).into(),
    ])
    .spacing(12.0)
    .into();

    let panel: Element<'_, Message> = widget::container(body)
        .padding(16)
        .width(Length::Fill)
        .height(Length::Fill)
        .class(cosmic::theme::Container::ContextDrawer { transparent: false })
        .into();

    widget::container(panel)
        .padding([0.0, 8.0, 8.0, 8.0])
        .width(Length::Fixed(SIDEBAR_W as f32))
        .height(Length::Fill)
        .into()
}
