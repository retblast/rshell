//! Sound and Wi-Fi controls on their system menu pages.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{App, Context, Window, div, prelude::*, px};

use crate::services::{audio_devices, wifi_networks};
use crate::theme::{ControlState, Tokens, controls, materials};
use crate::ui::osd::Mishap;

use super::view::SystemMenu;

#[derive(Default)]
pub(super) struct Controls {
    generation: u64,
    audio: Reading<audio_devices::State>,

    /// The latest requested input level while the worker confirms a write.
    microphone_target: Option<Rc<Cell<u8>>>,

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
        self.microphone_target = None;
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
        if self.devices.audio.pending || self.devices.microphone_target.is_some() {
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

    fn set_microphone_volume(&mut self, percent: u8, cx: &mut Context<Self>) {
        if self.devices.audio.pending {
            return;
        }
        if let Some(target) = &self.devices.microphone_target {
            if target.replace(percent) != percent {
                cx.notify();
            }
            return;
        }
        let Some(microphone) = self
            .devices
            .audio
            .value
            .as_ref()
            .and_then(|state| state.microphone.as_ref())
        else {
            return;
        };
        if microphone.percentage() == percent {
            return;
        }
        let target = Rc::new(Cell::new(percent));
        self.devices.microphone_target = Some(target.clone());
        let generation = self.devices.generation;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |menu, cx| {
            let result = write_latest_gain(&target, |level| {
                executor.spawn(async move { audio_devices::set_microphone_volume(level) })
            })
            .await;
            let _ = menu.update(cx, |menu, cx| {
                if menu.devices.generation != generation {
                    return;
                }
                menu.devices.microphone_target = None;
                match result {
                    Ok(reading) => {
                        if let Some(state) = &mut menu.devices.audio.value {
                            state.microphone = Some(reading);
                        }
                    }
                    Err(error) => menu.device_error(Mishap::SoundDevices, error, cx),
                }
                cx.notify();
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
        let pending = audio.pending || self.devices.microphone_target.is_some();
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
                .child(div().text_color(secondary).child("Audio levels"))
                .child(refresh),
        );
        let shell = self.shell.read(cx);
        let volume = shell.device_state().volumes().next();
        let output = volume.map(|volume| shell.volume_request.unwrap_or(volume.volume));
        let on_output = cx.listener(|view, percent: &u8, _, cx| {
            view.shell.update(cx, |shell, _| shell.set_volume(*percent));
            cx.notify();
        });
        section = section.child(sound_level(
            "sound-output-volume",
            "Output volume",
            output,
            volume.is_some_and(|volume| volume.is_muted()),
            move |percent, window, cx| on_output(&percent, window, cx),
            tokens,
        ));
        if let Some(microphone) = audio
            .value
            .as_ref()
            .and_then(|state| state.microphone.as_ref())
        {
            let value = self
                .devices
                .microphone_target
                .as_ref()
                .map_or_else(|| microphone.percentage(), |target| target.get());
            let muted = microphone.muted;
            let on_gain = cx.listener(|view, percent: &u8, _, cx| {
                view.set_microphone_volume(*percent, cx);
            });
            section = section
                .child(sound_level(
                    "sound-microphone-volume",
                    "Input level",
                    Some(value),
                    muted,
                    move |percent, window, cx| on_gain(&percent, window, cx),
                    tokens,
                ))
                .child(controls::maybe_projective_press(
                    controls::projective_toggle(
                        "microphone-mute",
                        "Mute microphone",
                        muted,
                        tokens,
                    )
                    .when(!pending, |button| {
                        button.on_click(cx.listener(move |view, _, _, cx| {
                            view.request_audio(
                                Some(audio_devices::Action::MicrophoneMute(!muted)),
                                cx,
                            );
                        }))
                    }),
                    tokens,
                    !pending,
                ));
        }
        if audio.pending {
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
                    .child(controls::press_content(
                        format!("{security} · {strength}"),
                        tokens,
                    ))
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

fn sound_level(
    id: &'static str,
    label: &'static str,
    value: Option<u8>,
    muted: bool,
    on_change: impl Fn(u8, &mut Window, &mut App) + 'static,
    tokens: &Tokens,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let (_, _, secondary) = materials::frost_palette(tokens);
    let reading = match value {
        Some(value) if muted => format!("Muted · {value}%"),
        Some(value) => format!("{value}%"),
        None => "Unavailable".to_owned(),
    };
    controls::level_well(format!("{id}-well"), tokens)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(label)
                .child(div().text_color(secondary).child(reading)),
        )
        .child(controls::slider(id, label, value, on_change, tokens))
}

/// Keep at most one write on the worker. A drag may cross many positions
/// before that write completes. Only the last one needs another write.
async fn write_latest_gain<F: Future>(target: &Cell<u8>, write: impl Fn(u8) -> F) -> F::Output {
    loop {
        let level = target.get();
        let result = write(level).await;
        if level == target.get() {
            return result;
        }
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    fn test_ui_system_menu_devices_write_latest_gain_coalesces_drag() -> Result<()> {
        // -- Setup & Fixtures
        let target = Cell::new(20);
        let writes = std::cell::RefCell::new(Vec::new());

        // -- Exec
        let confirmed = futures_lite::future::block_on(write_latest_gain(&target, |level| {
            writes.borrow_mut().push(level);
            if level == 20 {
                target.set(45);
                target.set(84);
                target.set(63);
            }
            std::future::ready(level)
        }));

        // -- Check
        assert_eq!(*writes.borrow(), [20, 63]);
        assert_eq!(confirmed, 63);
        Ok(())
    }
}

// endregion: --- Tests
