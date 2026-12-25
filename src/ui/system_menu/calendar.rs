//! The local month calendar in the system menu.

use gpui::Context;

use crate::theme::{Tokens, calendar};

use super::view::SystemMenu;

#[derive(Default)]
pub(super) struct Calendar {
    state: calendar::CalendarState,
    agenda: Option<calendar::AgendaState>,
}

impl SystemMenu {
    pub(super) fn open_calendar(&mut self, cx: &mut Context<Self>) {
        self.calendar = Some(Calendar::default());
        let locale = cx
            .background_executor()
            .spawn(async { calendar::CalendarLocale::read() });
        let agenda = cx
            .background_executor()
            .spawn(async { calendar::AgendaState::read_khal() });
        cx.spawn(async move |menu, cx| {
            let locale = locale.await;
            let _ = menu.update(cx, |menu, cx| {
                if let Some(calendar) = menu.calendar.as_mut() {
                    if let Some(locale) = locale {
                        calendar.state.set_locale(locale);
                    }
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
            calendar.state.move_month(months, today);
            cx.notify();
        }
    }

    pub(super) fn select_calendar_day(&mut self, date: chrono::NaiveDate, cx: &mut Context<Self>) {
        if let Some(calendar) = self.calendar.as_mut() {
            calendar.state.select(date);
            cx.notify();
        }
    }

    pub(super) fn calendar_page(
        &self,
        calendar: &Calendar,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let today = self.shell.read(cx).clock.date_naive();
        let menu = cx.entity();
        let select = menu.clone();
        calendar::calendar_page_with_selection(
            &calendar.state,
            today,
            calendar
                .agenda
                .as_ref()
                .unwrap_or(&calendar::AgendaState::Loading),
            tokens,
            move |months, _window, cx| {
                menu.update(cx, |menu, cx| menu.move_calendar_month(months, cx));
            },
            move |date, _window, cx| {
                select.update(cx, |menu, cx| menu.select_calendar_day(date, cx));
            },
        )
    }
}
