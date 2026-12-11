//! Logind actions on the Connections & power page.

use gpui_kit::{Context, div, prelude::*};

use crate::services::power_actions::{self, Action, Capabilities, Capability};
use crate::theme::{ControlState, Tokens, controls, materials};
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
    ) -> gpui_kit::Div {
        let (_, _, secondary) = materials::frost_palette(tokens);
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
            let state = if available {
                ControlState::Resting
            } else {
                ControlState::Disabled
            };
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
            section = section.child(controls::maybe_projective_press(
                controls::projective_ghost(id, tokens, state)
                    .w_full()
                    .justify_between()
                    .aria_label(label_with_status)
                    .child(controls::press_content(label, tokens))
                    .child(div().text_color(secondary).child(hint))
                    .when(available && power.confirm.is_none(), |button| {
                        button.on_click(cx.listener(move |view, _, _, cx| {
                            if action == Action::Suspend {
                                view.execute_power_action(action, cx);
                            } else {
                                view.power_actions.confirm = Some(action);
                                cx.notify();
                            }
                        }))
                    }),
                tokens,
                available && power.confirm.is_none(),
            ));
        }
        if let Some(action) = power.confirm {
            let label = if action == Action::Restart {
                "Confirm Restart"
            } else {
                "Confirm Shut Down"
            };
            section = section.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        controls::droplet_button(
                            "cancel-power",
                            "Cancel",
                            controls::Tone::Neutral,
                            tokens,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.power_actions.confirm = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        controls::droplet_button(
                            "confirm-power",
                            label,
                            controls::Tone::Danger,
                            tokens,
                        )
                        .when(
                            !busy && power.capabilities.get(action).can_request(),
                            |button| {
                                button.on_click(cx.listener(move |view, _, _, cx| {
                                    view.execute_power_action(action, cx);
                                }))
                            },
                        ),
                    ),
            );
        }
        section
    }
}
