//! Sound and Wi-Fi controls on the Connections & power page.

use gpui_kit::{Context, div, prelude::*, px};

use crate::services::{audio_devices, wifi_networks};
use crate::theme::{ControlState, Tokens, controls, materials};
use crate::ui::osd::Mishap;

use super::view::SystemMenu;

#[derive(Default)]
pub(super) struct Controls {
    generation: u64,
    audio: Reading<audio_devices::State>,
    wifi: Reading<Vec<wifi_networks::Network>>,
}

#[derive(Default)]
struct Reading<T> {
    value: Option<T>,
    pending: bool,
    failed: bool,
}

impl<T> Reading<T> {
    fn apply(&mut self, result: crate::Result<T>) -> Option<crate::Error> {
        self.pending = false;
        self.failed = result.is_err();
        match result {
            Ok(value) => {
                self.value = Some(value);
                None
            }
            Err(error) => Some(error),
        }
    }
}

impl Controls {
    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.audio = Reading::default();
        self.wifi = Reading::default();
    }

    pub(super) fn wifi_pending(&self) -> bool {
        self.wifi.pending
    }
}

impl SystemMenu {
    pub(super) fn request_audio(
        &mut self,
        action: Option<audio_devices::Action>,
        cx: &mut Context<Self>,
    ) {
        if self.devices.audio.pending {
            return;
        }
        self.devices.audio.pending = true;
        let generation = self.devices.generation;
        let changed = action.is_some();
        let work = cx
            .background_executor()
            .spawn(async move { audio_devices::run(action) });
        cx.spawn(async move |menu, cx| {
            let result = work.await;
            let _ = menu.update(cx, |menu, cx| {
                if menu.devices.generation == generation {
                    let error = menu.devices.audio.apply(result);
                    if let Some(error) = error
                        && changed
                    {
                        menu.device_error(Mishap::SoundDevices, error, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn request_wifi(
        &mut self,
        action: Option<wifi_networks::Action>,
        cx: &mut Context<Self>,
    ) {
        if self.devices.wifi.pending {
            return;
        }
        self.devices.wifi.pending = true;
        let generation = self.devices.generation;
        let mishap = match &action {
            Some(wifi_networks::Action::Refresh) => Some(Mishap::WifiNetworks),
            Some(wifi_networks::Action::Connect(_)) => Some(Mishap::ConnectWifi),
            None => None,
        };
        let work = cx
            .background_executor()
            .spawn(async move { wifi_networks::run(action) });
        cx.spawn(async move |menu, cx| {
            let result = work.await;
            let _ = menu.update(cx, |menu, cx| {
                if menu.devices.generation == generation {
                    let error = menu.devices.wifi.apply(result);
                    if let (Some(mishap), Some(error)) = (mishap, error) {
                        menu.device_error(mishap, error, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn device_error(&self, mishap: Mishap, error: crate::Error, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            shell.osd.fail(mishap, error, &mut shell.failure_history);
            cx.notify();
        });
    }

    pub(super) fn audio_controls(&self, tokens: &Tokens, cx: &mut Context<Self>) -> gpui_kit::Div {
        let (_, _, secondary) = materials::frost_palette(tokens);
        let audio = &self.devices.audio;
        let pending = audio.pending;
        let refresh = controls::maybe_projective_press(
            controls::projective_ghost("refresh-audio", tokens, ControlState::Resting)
                .child(controls::press_content("Refresh", tokens))
                .aria_label("Refresh sound devices")
                .when(!pending, |button| {
                    button.on_click(cx.listener(|view, _, _, cx| view.request_audio(None, cx)))
                }),
            tokens,
            !pending,
        );
        let mut section = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_color(secondary).child("Sound"))
                .child(refresh),
        );
        if pending {
            section = section.child(div().text_color(secondary).child("Reading sound devices…"));
        } else if audio.failed {
            section = section.child(
                div()
                    .text_color(secondary)
                    .child("Sound status unavailable"),
            );
        }
        let Some(state) = &audio.value else {
            return section;
        };
        for (label, direction, devices) in [
            ("Output", audio_devices::Direction::Output, &state.outputs),
            ("Input", audio_devices::Direction::Input, &state.inputs),
        ] {
            section = section.child(div().text_color(secondary).child(label));
            if devices.is_empty() {
                section = section.child(div().text_color(secondary).child("No devices"));
            }
            for device in devices {
                let id = device.id;
                let endpoint = device.clone();
                let state = if device.selected {
                    ControlState::Selected
                } else {
                    ControlState::Resting
                };
                section = section.child(controls::maybe_projective_press(
                    controls::projective_ghost(format!("audio-device-{label}-{id}"), tokens, state)
                        .w_full()
                        .gap_2()
                        .aria_selected(device.selected)
                        .aria_label(format!("{label}, {}", device.name))
                        .child(controls::press_content(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .child(device.name.clone()),
                            tokens,
                        ))
                        .children(device.selected.then_some("Default"))
                        .when(!pending && !device.selected, |button| {
                            button.on_click(cx.listener(move |view, _, _, cx| {
                                view.request_audio(
                                    Some(audio_devices::Action::Select(
                                        direction,
                                        endpoint.clone(),
                                    )),
                                    cx,
                                );
                            }))
                        }),
                    tokens,
                    !pending && !device.selected,
                ));
            }
        }
        if let Some(microphone) = &state.microphone {
            let value = microphone.percentage();
            let muted = microphone.muted;
            section = section.child(controls::projective_press(
                controls::projective_toggle("microphone-mute", "Mute microphone", muted, tokens)
                    .when(!pending, |button| {
                        button.on_click(cx.listener(move |view, _, _, cx| {
                            view.request_audio(
                                Some(audio_devices::Action::MicrophoneMute(!muted)),
                                cx,
                            );
                        }))
                    }),
                tokens,
            ));
            let mut gain = div().flex().items_center().gap_1().child(
                div()
                    .flex_1()
                    .text_color(secondary)
                    .child(format!("Input level {value}%")),
            );
            for (id, label, symbol, target) in [
                (
                    "quieter",
                    "Lower microphone level",
                    "−",
                    value.saturating_sub(5),
                ),
                (
                    "louder",
                    "Raise microphone level",
                    "+",
                    value.saturating_add(5).min(100),
                ),
            ] {
                gain = gain.child(controls::maybe_projective_press(
                    controls::projective_ghost(id, tokens, ControlState::Resting)
                        .aria_label(label)
                        .child(controls::press_content(symbol, tokens))
                        .when(!pending && value != target, |button| {
                            button.on_click(cx.listener(move |view, _, _, cx| {
                                view.request_audio(
                                    Some(audio_devices::Action::MicrophoneVolume(target)),
                                    cx,
                                );
                            }))
                        }),
                    tokens,
                    !pending && value != target,
                ));
            }
            section = section.child(gain);
        }
        section
    }

    pub(super) fn wifi_controls(&self, tokens: &Tokens, cx: &mut Context<Self>) -> gpui_kit::Div {
        let (_, _, secondary) = materials::frost_palette(tokens);
        let wifi = &self.devices.wifi;
        let pending = wifi.pending;
        let refresh = controls::maybe_projective_press(
            controls::projective_ghost("refresh-wifi", tokens, ControlState::Resting)
                .child(controls::press_content("Scan", tokens))
                .aria_label("Scan for Wi-Fi networks")
                .when(!pending, |button| {
                    button.on_click(cx.listener(|view, _, _, cx| {
                        view.request_wifi(Some(wifi_networks::Action::Refresh), cx);
                    }))
                }),
            tokens,
            !pending,
        );
        let mut section = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_color(secondary).child("Wi-Fi networks"))
                .child(refresh),
        );
        if pending {
            section = section.child(
                div()
                    .text_color(secondary)
                    .child("Waiting for NetworkManager…"),
            );
        } else if wifi.failed {
            section = section.child(
                div()
                    .text_color(secondary)
                    .child("Wi-Fi status unavailable"),
            );
        } else if wifi.value.as_ref().is_some_and(Vec::is_empty) {
            section = section.child(div().text_color(secondary).child("No networks found"));
        }
        for (index, network) in wifi.value.iter().flatten().enumerate() {
            let selection = if network.connected {
                ControlState::Selected
            } else {
                ControlState::Resting
            };
            let security = if network.security == "--" || network.security.is_empty() {
                "Open network"
            } else {
                network.security.as_str()
            };
            let strength = if network.connected {
                "Connected".to_owned()
            } else {
                format!("{}%", network.strength)
            };
            let name = network.ssid.clone();
            let enabled = !pending && !network.connected;
            let network = network.clone();
            section = section.child(controls::maybe_projective_press(
                controls::projective_ghost(format!("wifi-network-{index}"), tokens, selection)
                    .w_full()
                    .gap_2()
                    .aria_selected(network.connected)
                    .aria_label(format!("{name}, {security}, {strength}"))
                    .child(controls::press_content(
                        div().flex_1().min_w(px(0.)).truncate().child(name),
                        tokens,
                    ))
                    .child(controls::press_content(strength, tokens))
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |view, _, _, cx| {
                            view.request_wifi(
                                Some(wifi_networks::Action::Connect(network.clone())),
                                cx,
                            );
                        }))
                    }),
                tokens,
                enabled,
            ));
        }
        section
    }
}
