//! Logind actions on the Power page.

use gpui::{Context, div, prelude::*};

use crate::services::power_actions::{self, Action, Capabilities, Capability};
use crate::theme::{Tokens, button, row::Row};
use crate::ui::osd::Mishap;

use super::view::SystemMenu;

#[derive(Default)]
pub(super) struct Controls {
    generation: u64,
    capabilities: Capabilities,
    checking: bool,
    executing: bool,
    confirm: Option<Action>,
}

impl Controls {
    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.confirm = None;
        self.checking = false;
    }
}

impl SystemMenu {
    pub(super) fn read_power_actions(&mut self, cx: &mut Context<Self>) {
        self.power_actions.checking = true;
        let generation = self.power_actions.generation;
        let read = cx.background_executor().spawn(power_actions::read());
        cx.spawn(async move |menu, cx| {
            let state = read.await;
            let _ = menu.update(cx, |menu, cx| {
                if menu.power_actions.generation == generation {
                    menu.power_actions.checking = false;
                    menu.power_actions.capabilities = state.unwrap_or_default();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn execute_power_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.power_actions.executing {
            return;
        }
        self.power_actions.confirm = None;
        self.power_actions.executing = true;
        let generation = self.power_actions.generation;
        let run = cx
            .background_executor()
            .spawn(power_actions::execute(action));
        let shell = self.shell.clone();
        cx.spawn(async move |menu, cx| {
            let result = run.await;
            if let Err(error) = result {
                shell.update(cx, |shell, cx| {
                    let mishap = match action {
                        Action::Suspend => Mishap::Suspend,
                        Action::Restart => Mishap::Restart,
                        Action::ShutDown => Mishap::ShutDown,
                    };
                    shell.osd.fail(mishap, error, &mut shell.failure_history);
                    cx.notify();
                });
            }
            let _ = menu.update(cx, |menu, cx| {
                menu.power_actions.executing = false;
                if menu.power_actions.generation == generation {
                    menu.read_power_actions(cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn system_power_actions(
        &self,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let power = &self.power_actions;
        let busy = power.checking || power.executing;
        let mut section = div().flex().flex_col().gap_2();
        for action in Action::ALL {
            let (id, label) = match action {
                Action::Suspend => ("suspend-system", "Suspend"),
                Action::Restart => ("restart-system", "Restart"),
                Action::ShutDown => ("power-off-system", "Shut Down"),
            };
            let capability = power.capabilities.get(action);
            let available = !busy && capability.can_request();
            let hint = match capability {
                _ if power.checking => "Checking…",
                _ if power.executing => "Waiting…",
                Capability::Available => "",
                Capability::Authentication => "Authentication required",
                Capability::Inhibited => "Blocked by another app",
                Capability::Denied => "Permission denied",
                Capability::Unavailable => "Unavailable",
            };
            let label_with_status = if hint.is_empty() {
                label.to_owned()
            } else {
                format!("{label}, {hint}")
            };
            let mut entry = Row::new(id, label)
                .aria_label(label_with_status)
                .trailing_label(hint)
                .disabled(!available);
            if available && power.confirm.is_none() {
                entry = entry.on_click(cx.listener(move |view, _, _, cx| {
                    if action == Action::Suspend {
                        view.execute_power_action(action, cx);
                    } else {
                        view.power_actions.confirm = Some(action);
                        cx.notify();
                    }
                }));
            }
            section = section.child(entry.build(tokens));
        }
        if let Some(action) = power.confirm {
            let label = if action == Action::Restart {
                "Confirm Restart"
            } else {
                "Confirm Shut Down"
            };
            let enabled = !busy && power.capabilities.get(action).can_request();
            section = section.child(
                div()
                    .flex()
                    .gap_2()
                    .child(button::styled(
                        "cancel-power",
                        "Cancel",
                        "Cancel",
                        button::Tone::Neutral.style(tokens),
                        None,
                        true,
                        tokens,
                        cx.listener(|view, _, _, cx| {
                            view.power_actions.confirm = None;
                            cx.notify();
                        }),
                    ))
                    .child(button::styled(
                        "confirm-power",
                        label,
                        label,
                        button::Tone::Danger.style(tokens),
                        None,
                        enabled,
                        tokens,
                        cx.listener(move |view, _, _, cx| {
                            view.execute_power_action(action, cx);
                        }),
                    )),
            );
        }
        section
    }
}
