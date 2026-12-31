//! "Change timestamp to" dialog: a month calendar and a time field.

use crate::calendar;
use crate::message::Message;
use cosmic::iced::alignment::Vertical;
use cosmic::iced::Length;
use cosmic::widget::{self, button, calendar as calendar_widget, dialog, text_input};
use cosmic::Element;
use jiff::civil::{Date, Weekday};
use jiff::ToSpan;

/// The dialog's state: the chosen day (and the month shown) and the time text.
#[derive(Clone, Debug)]
pub struct Dialog {
    pub model: calendar_widget::CalendarModel,
    pub time: String,
    pub error: Option<String>,
    /// How many files the change applies to.
    pub count: usize,
    /// A day in the currently visible month was explicitly chosen. Moving to
    /// another month clears it, so Apply stays disabled until a day is picked.
    pub day_selected: bool,
}

impl Dialog {
    /// Starts the dialog at the date and time of `wall` (a capture date).
    pub fn from_wall(wall: i64, count: usize) -> Self {
        let (year, month, day) = calendar::civil_from_days(wall.div_euclid(86_400));
        let date = Date::new(year as i16, month as i8, day as i8)
            .unwrap_or_else(|_| jiff::Zoned::now().date());
        let seconds = wall.rem_euclid(86_400);
        let time = format!("{:02}:{:02}", seconds / 3600, (seconds / 60) % 60);
        Self {
            model: calendar_widget::CalendarModel::new(date, date),
            time,
            error: None,
            count,
            day_selected: true,
        }
    }

    /// Shows the previous month. The 1st is used for the arithmetic so months
    /// with fewer days (like stepping back from the 31st) cannot fail.
    pub fn prev_month(&mut self) {
        let first = self.model.visible.first_of_month();
        if let Ok(prev) = first.checked_sub(1.month()) {
            self.model.visible = prev;
            self.day_selected = false;
        }
    }

    /// Shows the next month.
    pub fn next_month(&mut self) {
        let first = self.model.visible.first_of_month();
        if let Ok(next) = first.checked_add(1.month()) {
            self.model.visible = next;
            self.day_selected = false;
        }
    }

    /// The currently selected day as a readable label, for the dialog caption.
    pub fn selected_label(&self) -> String {
        let date = self.model.selected;
        let month = calendar::MONTHS[(date.month() - 1) as usize];
        format!("{} {} {}", date.day(), month, date.year())
    }
}

/// Parses `HH:MM` (also `H:MM` or `HH:MM:SS`) into hour and minute.
pub fn parse_time(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split(':');
    let hour: u32 = parts.next()?.trim().parse().ok()?;
    let minute: u32 = parts.next()?.trim().parse().ok()?;
    if let Some(second) = parts.next() {
        let _: u32 = second.trim().parse().ok()?;
    }
    (hour < 24 && minute < 60).then_some((hour, minute))
}

pub fn view(d: &Dialog) -> Element<'_, Message> {
    let dates = calendar_widget::calendar(
        &d.model,
        Message::TimestampDate,
        || Message::TimestampPrevMonth,
        || Message::TimestampNextMonth,
        Weekday::Monday,
    );
    let time_field = text_input::text_input("HH:MM", d.time.as_str())
        .on_input(Message::TimestampTime)
        .on_submit(|_| Message::TimestampApply)
        .width(Length::Fixed(120.0));
    let time_row =
        widget::row::with_children(vec![widget::text::body("Time").into(), time_field.into()])
            .spacing(12.0)
            .align_y(Vertical::Center);

    let selected_text = if d.day_selected {
        format!("Selected date: {}", d.selected_label())
    } else {
        "Pick a day above to enable Apply.".to_string()
    };
    let mut controls: Vec<Element<'_, Message>> = vec![
        dates.into(),
        widget::text::body(selected_text).into(),
        time_row.into(),
    ];
    if let Some(error) = &d.error {
        controls.push(widget::text::body(error.clone()).into());
    }

    let body = match d.count {
        1 => "Change the capture date and time of the selected file.".to_string(),
        n => format!("Change the capture date and time of the {n} selected files."),
    };
    dialog::dialog()
        .title("Change timestamp to")
        .body(body)
        .control(widget::column::with_children(controls).spacing(12.0))
        .primary_action(
            button::suggested("Apply")
                .on_press_maybe(d.day_selected.then_some(Message::TimestampApply)),
        )
        .secondary_action(button::standard("Cancel").on_press(Message::TimestampCancel))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_times() {
        assert_eq!(parse_time("14:05"), Some((14, 5)));
        assert_eq!(parse_time("9:30"), Some((9, 30)));
        assert_eq!(parse_time("23:59:59"), Some((23, 59)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("12:60"), None);
        assert_eq!(parse_time("noon"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn months_step_over_short_months() {
        let wall = calendar::wall_from_parts(2026, 3, 31, 12, 0, 0);
        let mut d = Dialog::from_wall(wall, 1);
        d.prev_month();
        assert_eq!(
            (
                d.model.visible.year(),
                d.model.visible.month(),
                d.model.visible.day()
            ),
            (2026, 2, 1)
        );
        assert!(!d.day_selected);
        assert_eq!(
            (d.model.selected.year(), d.model.selected.month()),
            (2026, 3)
        );
        d.next_month();
        assert_eq!((d.model.visible.year(), d.model.visible.month()), (2026, 3));
        assert!(!d.day_selected);
    }
}
