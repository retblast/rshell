//! The local month calendar in the system menu.

use std::{collections::HashSet, time::Duration};

use chrono::{Datelike, Months, NaiveDate, Weekday};
use gpui_kit::{Context, Role, div, prelude::*, px};
use serde::Deserialize;

use crate::services::volume::run_bounded;
use crate::theme::{ControlState, MaterialType, Tokens, controls, materials};

use super::view::SystemMenu;

#[derive(Default)]
pub(super) struct Calendar {
    month: Option<NaiveDate>,
    locale: CalendarLocale,
    agenda: Option<crate::Result<Vec<AgendaEvent>>>,
    scroll: controls::PageScroll,
}

#[derive(Deserialize)]
struct AgendaEvent {
    title: String,
    uid: String,

    #[serde(rename = "start-long")]
    start: String,

    #[serde(rename = "all-day", default)]
    all_day: String,
}

impl AgendaEvent {
    fn read() -> crate::Result<Vec<Self>> {
        let arguments = [
            "list",
            "--json",
            "title",
            "--json",
            "uid",
            "--json",
            "start-long",
            "--json",
            "all-day",
            "today",
            "7d",
        ]
        .map(str::to_owned);
        let output = run_bounded("khal", &arguments, Duration::from_secs(2))?;
        Self::parse(&output)
    }

    fn parse(output: &str) -> crate::Result<Vec<Self>> {
        // Khal outputs one JSON array for each day. Deduplicate events that
        // span several days without hiding later occurrences of recurring events.
        let mut seen = HashSet::new();
        let mut events = Vec::new();
        let arrays = serde_json::Deserializer::from_str(output).into_iter::<Vec<Self>>();
        for array in arrays {
            for event in array? {
                if seen.insert((event.uid.clone(), event.start.clone())) {
                    events.push(event);
                    if events.len() == 12 {
                        return Ok(events);
                    }
                }
            }
        }
        Ok(events)
    }
}

struct CalendarLocale {
    first_weekday: u32,
    weekdays: Vec<String>,
    months: Vec<String>,
}

impl Default for CalendarLocale {
    fn default() -> Self {
        Self {
            first_weekday: Weekday::Mon.num_days_from_sunday(),
            weekdays: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            months: [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }
}

impl CalendarLocale {
    fn read() -> Self {
        let arguments = ["first_weekday", "week-1stday", "abday", "mon"].map(str::to_owned);
        run_bounded("locale", &arguments, Duration::from_secs(1))
            .ok()
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let weekday: u32 = lines.next()?.trim().parse().ok()?;
        let base = match lines.next()?.trim() {
            "19971130" => Weekday::Sun,
            "19971201" => Weekday::Mon,
            _ => return None,
        };
        if !(1..=7).contains(&weekday) {
            return None;
        }
        let weekdays: Vec<_> = lines.next()?.split(';').map(str::to_owned).collect();
        let months: Vec<_> = lines.next()?.split(';').map(str::to_owned).collect();
        if weekdays.len() != 7 || months.len() != 12 {
            return None;
        }
        Some(Self {
            first_weekday: (base.num_days_from_sunday() + weekday - 1) % 7,
            weekdays,
            months,
        })
    }
}

impl SystemMenu {
    pub(super) fn open_calendar(&mut self, cx: &mut Context<Self>) {
        self.calendar = Some(Calendar::default());
        let locale = cx
            .background_executor()
            .spawn(async { CalendarLocale::read() });
        let agenda = cx
            .background_executor()
            .spawn(async { AgendaEvent::read() });
        cx.spawn(async move |menu, cx| {
            let locale = locale.await;
            let _ = menu.update(cx, |menu, cx| {
                if let Some(calendar) = menu.calendar.as_mut() {
                    calendar.locale = locale;
                    cx.notify();
                }
            });
            let agenda = agenda.await;
            let _ = menu.update(cx, |menu, cx| {
                if let Some(calendar) = menu.calendar.as_mut() {
                    calendar.agenda = Some(agenda);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn move_calendar_month(&mut self, months: i8, cx: &mut Context<Self>) {
        let today = self.shell.read(cx).clock.date_naive();
        if let Some(calendar) = self.calendar.as_mut() {
            if months == 0 {
                calendar.month = None;
            } else {
                calendar.month = shift_month(calendar.month.unwrap_or(today), months);
            }
            cx.notify();
        }
    }

    pub(super) fn calendar_page(
        &self,
        calendar: &Calendar,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let today = self.shell.read(cx).clock.date_naive();
        let shown = calendar.month.unwrap_or(today);
        let (_, _, secondary) = materials::frost_palette(tokens);
        let (today_fill, today_edge, today_ink) =
            materials::resolve_style(ControlState::Selected, MaterialType::Utility, tokens);
        let month_name = &calendar.locale.months[shown.month0() as usize];
        let mut days = div()
            .id("calendar-month")
            .role(Role::Grid)
            .aria_label(format!("{month_name} {}", shown.year()))
            .flex()
            .flex_col()
            .gap_1();
        days = days.child(div().flex().gap_1().children((0..7).map(|column| {
            let name =
                &calendar.locale.weekdays[((calendar.locale.first_weekday + column) % 7) as usize];
            div()
                .flex_1()
                .min_w(px(0.))
                .text_center()
                .truncate()
                .text_color(secondary)
                .text_size(px(12.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(name.clone())
        })));
        let cells = month_cells(shown, calendar.locale.first_weekday);
        for (row_number, row) in cells.as_chunks::<7>().0.iter().enumerate() {
            days = days.child(
                div()
                    .id(("calendar-week", row_number))
                    .role(Role::Row)
                    .flex_shrink_0()
                    .text_size(px(13.))
                    .flex()
                    .gap_1()
                    .children(row.iter().map(|day| {
                        let cell = div()
                            .flex_1()
                            .min_w(px(0.))
                            .min_h(px(tokens.controls.target))
                            .flex()
                            .items_center()
                            .justify_center();
                        if let Some(day) = day {
                            let today_label = if *day == today { ", today" } else { "" };
                            let label =
                                format!("{month_name} {}, {}{today_label}", day.day(), day.year());
                            cell.child(
                                div()
                                    .id(("calendar-day", day.day() as usize))
                                    .role(Role::GridCell)
                                    .aria_label(label)
                                    .min_w(px(tokens.controls.target))
                                    .min_h(px(tokens.controls.target))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(tokens.inset_radius()))
                                    .when(*day == today, |day| {
                                        day.bg(today_fill)
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(today_ink)
                                            .when_some(today_edge, |day, edge| {
                                                day.border_1().border_color(edge)
                                            })
                                    })
                                    .child(day.day().to_string()),
                            )
                        } else {
                            cell
                        }
                    })),
            );
        }
        let controls = div().flex().justify_between().gap_2().children(
            [(-1, "Previous month"), (0, "Today"), (1, "Next month")]
                .into_iter()
                .map(|(months, label)| {
                    controls::projective_press(
                        controls::projective_ghost(label, tokens, ControlState::Resting)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.move_calendar_month(months, cx)
                            }))
                            .child(controls::press_content(label, tokens)),
                        tokens,
                    )
                }),
        );
        let body = div()
            .id("calendar-page")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(format!("{month_name} {}", shown.year())),
            )
            .child(controls)
            .child(days)
            .child(div().text_color(secondary).child("Next seven days"))
            .child(agenda(&calendar.agenda));
        let body = controls::ring_room(body, controls::FocusShape::Rectangle, tokens);
        controls::reveal_focus(body, &calendar.scroll, tokens)
    }
}

fn agenda(events: &Option<crate::Result<Vec<AgendaEvent>>>) -> gpui_kit::Stateful<gpui_kit::Div> {
    let list = div()
        .id("calendar-agenda")
        .role(Role::List)
        .aria_label("Upcoming events")
        .flex()
        .flex_col()
        .gap_1();
    match events {
        None => list.child("Reading agenda…"),
        Some(Err(_)) => list.child("Agenda unavailable"),
        Some(Ok(events)) if events.is_empty() => list.child("No upcoming events"),
        Some(Ok(events)) => list.children(events.iter().enumerate().map(|(index, event)| {
            let time = if event.all_day.eq_ignore_ascii_case("true") {
                format!("{} · All day", event.start)
            } else {
                event.start.clone()
            };
            div()
                .id(("agenda-event", index))
                .role(Role::ListItem)
                .aria_label(format!("{}, {time}", event.title))
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(event.title.clone()),
                )
                .child(time)
        })),
    }
}

fn shift_month(date: NaiveDate, months: i8) -> Option<NaiveDate> {
    let first = date.with_day(1)?;
    let offset = Months::new(u32::from(months.unsigned_abs()));
    if months < 0 {
        first.checked_sub_months(offset)
    } else {
        first.checked_add_months(offset)
    }
}

fn month_cells(date: NaiveDate, first_weekday: u32) -> [Option<NaiveDate>; 42] {
    let Some(first) = date.with_day(1) else {
        return [None; 42];
    };
    let offset = (7 + first.weekday().num_days_from_sunday() - first_weekday) % 7;
    std::array::from_fn(|cell| {
        let day = u32::try_from(cell).ok()?.checked_sub(offset)? + 1;
        first.with_day(day)
    })
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ui_system_menu_calendar_agenda_keeps_distinct_repeat_occurrences() -> crate::Result<()>
    {
        // -- Exec
        let events = AgendaEvent::parse(
            r#"
            [{"uid":"holiday","title":"Holiday","start-long":"2024-02-28","all-day":"True"}]
            [{"uid":"holiday","title":"Holiday","start-long":"2024-02-28","all-day":"True"},
             {"uid":"lesson","title":"Lesson","start-long":"2024-02-29 09:00","all-day":"False"}]
            [{"uid":"lesson","title":"Lesson","start-long":"2024-03-01 09:00","all-day":"False"}]
            "#,
        )?;

        // -- Check
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].all_day, "True");
        assert_eq!(events[1].uid, events[2].uid);
        assert_ne!(events[1].start, events[2].start);
        Ok(())
    }

    #[test]
    fn test_ui_system_menu_calendar_month_cells_handles_leap_day_and_week_start()
    -> crate::Result<()> {
        // -- Setup & Fixtures
        let february = NaiveDate::from_ymd_opt(2024, 2, 29).ok_or("Should have a leap day")?;
        let march = NaiveDate::from_ymd_opt(2024, 3, 1).ok_or("Should have March")?;

        // -- Exec & Check
        let monday = month_cells(february, 1);
        let sunday = month_cells(february, 0);
        assert_eq!(monday[3].map(|date| date.day()), Some(1));
        assert_eq!(sunday[4].map(|date| date.day()), Some(1));
        assert_eq!(monday[31], Some(february));
        assert!(monday[32].is_none());
        assert_eq!(shift_month(february, 1), Some(march));
        assert_eq!(
            shift_month(march, -3).map(|date| (date.year(), date.month())),
            Some((2023, 12))
        );

        Ok(())
    }
}

// endregion: --- Tests
