//! The bar's clock and quick controls.

use std::sync::PoisonError;
use std::time::{Duration, Instant};

use crate::services::bluetooth_agent::Prompt;
use crate::theme::icons::IconName;
use crate::theme::text_input::{Input, InputState};
use gpui::Focusable;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, IntoElement, MouseButton, Pixels, Point, Render,
    Role, ScrollDelta, ScrollEvent, Subscription, Window, WindowBounds, WindowOptions, div, img,
    prelude::*, px, size,
};

use crate::services::network::{ConnectionKind, NetworkStatus};
use crate::services::quick_controls;
use crate::theme::{
    ControlState, Tokens, button, controls, icons::icon, level, materials, row::Row, slider, toggle,
};
use crate::ui::clipboard::ClipboardHistoryView;
use crate::ui::diagnostics::DiagnosticsView;
use crate::ui::osd::mishap;
use crate::ui::settings::SettingsPanel;
use crate::ui::shell::{DeferredWindowRequest, ShellApp, defer_window_open};
use crate::ui::{emerge, tooltip};

use super::devices;

use super::power;

use super::{calendar, capture_tools};

/// The layer-shell namespace of the system menu and the panels it shows.
pub(in crate::ui) const NAMESPACE: &str = "rshell-system-menu";

fn volume_icon(value: Option<u8>, muted: bool) -> IconName {
    // Precedence keeps the three silent states distinct: an
    // unavailable sink (slashed speaker) outranks the mute flag,
    // which outranks the level, so a muted sink at any level shows
    // the crossed speaker and an unmuted 0% sink shows the bare
    // speaker with no waves.
    match (value, muted) {
        (None, _) => IconName::VolumeOff,
        (_, true) => IconName::VolumeX,
        (Some(0), _) => IconName::Volume,
        (Some(1..=49), _) => IconName::Volume1,
        (Some(_), _) => IconName::Volume2,
    }
}

fn network_indicator(status: &NetworkStatus) -> (IconName, String) {
    match status {
        NetworkStatus::Unavailable => (IconName::WifiOff, "Network status unavailable".into()),
        NetworkStatus::Disconnected => (IconName::Unplug, "Network disconnected".into()),
        NetworkStatus::Connecting => (IconName::WifiSync, "Connecting to network".into()),
        NetworkStatus::LocalOnly => (IconName::Network, "Local network connected".into()),
        NetworkStatus::Connected { name, kind } => match kind {
            ConnectionKind::Wifi(strength) => (
                match strength {
                    Some(0..=19) => IconName::WifiZero,
                    Some(20..=44) => IconName::WifiLow,
                    Some(45..=69) => IconName::WifiHigh,
                    _ => IconName::Wifi,
                },
                match strength {
                    Some(percent) => format!("{name} · Wi-Fi {percent}%"),
                    None => format!("{name} · Wi-Fi"),
                },
            ),
            ConnectionKind::Ethernet => (IconName::EthernetPort, format!("{name} · Ethernet")),
            ConnectionKind::Other => (IconName::Network, name.clone()),
        },
    }
}

fn battery_icon(battery: &crate::services::device_state::BatteryState) -> IconName {
    match (battery.charging, battery.percentage) {
        (true, _) => IconName::BatteryCharging,
        (false, 0..=25) => IconName::BatteryLow,
        (false, 26..=70) => IconName::BatteryMedium,
        (false, _) => IconName::BatteryFull,
    }
}

pub(super) fn battery_indicator(
    id: &'static str,
    battery: &crate::services::device_state::BatteryState,
    ink: gpui::Rgba,
) -> gpui::Stateful<gpui::Div> {
    let symbol = battery_icon(battery);
    let label = if battery.charging {
        format!("Battery {}% · Charging", battery.percentage)
    } else {
        format!("Battery {}%", battery.percentage)
    };
    div()
        .id(id)
        .h(px(28.))
        .px_1()
        .flex()
        .items_center()
        .gap_1()
        .aria_label(label)
        .child(crate::theme::icons::sized_icon(symbol, 18., ink).flex_shrink_0())
}

#[derive(Clone, Copy)]
enum Control {
    Volume,
    Brightness,
}

impl Control {
    fn label(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Brightness => "Brightness",
        }
    }

    fn enabled(self, shell: &ShellApp) -> bool {
        match self {
            Self::Volume => shell.shell_config.shell.show_volume,
            Self::Brightness => shell.shell_config.shell.show_brightness,
        }
    }

    fn reading(self, shell: &ShellApp) -> (IconName, Option<u8>, bool) {
        match self {
            Self::Volume => {
                let volume = shell.device_state().volumes().next();
                let value = volume.map(|volume| volume.volume);
                let muted = volume.is_some_and(|volume| volume.is_muted());
                (volume_icon(value, muted), value, muted)
            }
            Self::Brightness => (IconName::Sun, shell.brightness_level(), false),
        }
    }

    fn adjust(self, shell: &mut ShellApp, steps: i8) {
        if !self.enabled(shell) || self.reading(shell).1.is_none() || steps == 0 {
            return;
        }
        match self {
            Self::Volume => shell.adjust_volume(5 * steps),
            Self::Brightness => shell.adjust_brightness(10 * steps),
        }
    }
}

#[derive(Default)]
pub(in crate::ui) struct SystemScroll {
    volume: ScrollSteps,
    brightness: ScrollSteps,
    display_brightness: std::collections::BTreeMap<String, ScrollSteps>,
}

#[derive(Default)]
struct ScrollSteps {
    pixels: f32,
    last: Option<std::time::Instant>,
}

impl ScrollSteps {
    fn push(&mut self, delta: ScrollDelta, now: std::time::Instant) -> i8 {
        const PIXELS_PER_STEP: f32 = 24.;
        let (x, y, precise) = match delta {
            ScrollDelta::Lines(point) => (point.x, point.y, false),
            ScrollDelta::Pixels(point) => (f32::from(point.x), f32::from(point.y), true),
        };
        if !y.is_finite() || y.abs() <= x.abs() {
            return 0;
        }
        if !precise {
            *self = Self::default();
            return y.signum() as i8;
        }
        if self
            .last
            .is_none_or(|last| now.duration_since(last) > Duration::from_millis(200))
            || (self.pixels != 0. && self.pixels.signum() != y.signum())
        {
            self.pixels = 0.;
        }
        self.last = Some(now);
        self.pixels += y.clamp(-72., 72.);
        let steps = (self.pixels / PIXELS_PER_STEP).trunc();
        self.pixels -= steps * PIXELS_PER_STEP;
        steps as i8
    }
}

impl ShellApp {
    pub(in crate::ui) fn toggle_keyboard_menu(
        &mut self,
        entry: MenuEntry,
        reply: std::sync::mpsc::Sender<String>,
        cx: &mut Context<Self>,
    ) {
        let surface_open = self.system_menu_window.is_some() || self.system_menu_request.is_some();
        if surface_open && self.system_menu_entry == Some(entry) {
            self.close_system_menu(cx);
            let _ = reply.send("closed".to_owned());
        } else if let Some(menu) = self
            .system_menu_window
            .and_then(|window| window.downcast::<SystemMenu>())
        {
            cx.defer(move |cx| {
                let result = menu.update(cx, |menu, window, cx| {
                    menu.back_to_controls(window, cx);
                    if entry == MenuEntry::Notifications {
                        menu.open_notifications(cx);
                    }
                });
                let response = if result.is_ok() {
                    "opened"
                } else {
                    "error: system menu closed before changing pages"
                };
                let _ = reply.send(response.to_owned());
            });
        } else {
            self.close_system_menu(cx);
            self.show_system_menu_with_reply(entry, None, Some(reply), cx);
        }
    }

    fn scroll_system_control(&mut self, control: Control, event: &ScrollEvent) {
        let scroll = match control {
            Control::Volume => &mut self.system_scroll.volume,
            Control::Brightness => &mut self.system_scroll.brightness,
        };
        let steps = scroll.push(event.delta, std::time::Instant::now());
        control.adjust(self, steps);
    }

    pub(in crate::ui) fn toggle_system_menu(
        &mut self,
        anchor: Option<emerge::OverlayAnchor>,
        cx: &mut Context<Self>,
    ) {
        if self.system_menu_window.is_some() || self.system_menu_request.is_some() {
            if self.system_menu_entry == Some(MenuEntry::Sensors) {
                self.close_system_menu(cx);
                self.show_system_menu(MenuEntry::Controls, anchor, cx);
            } else if anchor.is_some() {
                self.retract_system_menu(true, cx);
            } else {
                self.close_system_menu(cx);
            }
            return;
        }
        self.show_system_menu(MenuEntry::Controls, anchor, cx);
    }

    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) -> String {
        if self.settings_entity.is_some() || self.system_menu_entry == Some(MenuEntry::Settings) {
            self.close_system_menu(cx);
            "closed".to_owned()
        } else {
            self.close_system_menu(cx);
            self.show_system_menu(MenuEntry::Settings, None, cx);
            "opened".to_owned()
        }
    }

    fn toggle_sensor_menu(
        &mut self,
        anchor: Option<emerge::OverlayAnchor>,
        cx: &mut Context<Self>,
    ) {
        if self.system_menu_entry == Some(MenuEntry::Sensors) {
            self.retract_system_menu(true, cx);
        } else {
            self.close_system_menu(cx);
            self.show_system_menu(MenuEntry::Sensors, anchor, cx);
        }
    }

    fn show_system_menu(
        &mut self,
        entry: MenuEntry,
        anchor: Option<emerge::OverlayAnchor>,
        cx: &mut Context<Self>,
    ) {
        self.show_system_menu_with_reply(entry, anchor, None, cx);
    }

    fn show_system_menu_with_reply(
        &mut self,
        entry: MenuEntry,
        anchor: Option<emerge::OverlayAnchor>,
        reply: Option<std::sync::mpsc::Sender<String>>,
        cx: &mut Context<Self>,
    ) {
        self.discard_notification_toast(cx);
        self.close_clipboard_history(cx);
        self.close_launcher(cx);
        self.refresh_display_brightness();
        self.system_scroll.display_brightness.clear();
        if self.overview_visible() || self.overview_window_request.is_some() {
            self.hide_overview(cx);
        }

        let request = DeferredWindowRequest::default();
        self.system_menu_request = Some(request.clone());
        self.system_menu_entry = Some(entry);
        let shell = cx.entity();
        // Size for the home page. The overlay clamps this to the work area.
        // The header and session buttons stay outside the scroll viewport.
        let wells = usize::from(Control::Volume.enabled(self))
            + if Control::Brightness.enabled(self) {
                self.output_router.outputs().count()
            } else {
                0
            };
        let trays = if self.shell_config.shell.show_tray {
            self.tray_dock.trays().filter(|entry| entry.visible).count()
        } else {
            0
        };
        // Each well occupies 67 px and a 12 px gap. Tray buttons wrap.
        let controls = self.backdrop_tokens(NAMESPACE, None).0.controls;
        let well_height = controls.slider.well_top + 2. * controls.target;
        let height =
            (305. + (well_height + 12.) * wells as f32 + 38. * trays.div_ceil(10) as f32).max(400.);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                gpui::point(px(0.), px(0.)),
                size(px(384.), px(height)),
            ))),
            focus: true,
            ..Default::default()
        };
        let motion = self.overlay_motion(
            &mut options,
            NAMESPACE,
            self.bar_target.as_ref().map(|target| target.display_id),
            true,
            anchor,
            cx,
        );
        let failure_reply = reply.clone();
        defer_window_open(
            cx,
            request,
            "system menu",
            options,
            move |window, cx| cx.new(|cx| SystemMenu::new(shell, entry, motion, window, cx)),
            move |shell, handle| {
                shell.system_menu_request = None;
                shell.system_menu_window = Some(handle);
                if let Some(reply) = reply {
                    let _ = reply.send("opened".to_owned());
                }
            },
            move |shell| {
                shell.system_menu_request = None;
                shell.system_menu_entry = None;
                shell.osd.fail(
                    mishap::Mishap::Open(mishap::Surface::SystemMenu),
                    crate::Error::custom("could not open the layer surface"),
                    &mut shell.failure_history,
                );
                if let Some(reply) = failure_reply {
                    let _ = reply.send("error: failed to open system menu".to_owned());
                }
            },
        );
    }

    pub(in crate::ui) fn retract_system_menu(&mut self, toggle: bool, cx: &mut Context<Self>) {
        if !emerge::retract::<SystemMenu>(
            self.system_menu_window,
            toggle,
            emerge::Timing::new(&self.tokens),
            cx,
        ) {
            self.close_system_menu(cx);
        }
    }

    pub(in crate::ui) fn close_system_menu(&mut self, cx: &mut Context<Self>) {
        self.tray_menu = None;
        self.system_menu_entry = None;
        self.settings_entity = None;
        if let Some(request) = self.system_menu_request.take() {
            request.cancel();
        }
        if let Some(window) = self.system_menu_window.take() {
            self.remove_popup(window, cx);
        }
        cx.notify();
    }
}

fn tray_icon(
    shell: &ShellApp,
    entry: &crate::services::tray_dock_state::TrayEntry,
    ink: gpui::Rgba,
) -> gpui::AnyElement {
    let source = shell
        .tray_images
        .get(&entry.identity())
        .cloned()
        .map(gpui::ImageSource::Render)
        .or_else(|| entry.icon_path.clone().map(gpui::ImageSource::from));
    match source {
        Some(source) => img(source)
            .size(px(17.))
            .object_fit(gpui::ObjectFit::Contain)
            .into_any_element(),
        None => icon(IconName::AppWindow, ink)
            .flex_shrink_0()
            .into_any_element(),
    }
}

fn sensor_indicators(sample: &crate::services::sensors::Sample) -> impl Iterator<Item = String> {
    let processor = |label, usage: Option<u8>, heat: Option<f32>| match (usage, heat) {
        (Some(usage), Some(heat)) => Some(format!("{label} {usage}% · {heat:.0}°")),
        (Some(usage), None) => Some(format!("{label} {usage}%")),
        (None, Some(heat)) => Some(format!("{label} {heat:.0}°")),
        (None, None) => None,
    };
    let memory = sample
        .memory
        .filter(|(_, total)| *total > 0)
        .map(|(used, total)| {
            let percent = (used.min(total) as f64 / total as f64 * 100.).round() as u8;
            format!("RAM {percent}%")
        });
    [
        processor("CPU", sample.cpu, sample.cpu_temperature),
        memory,
        processor("GPU", sample.gpu_busy, sample.gpu_temperature),
    ]
    .into_iter()
    .flatten()
}

pub(in crate::ui) fn render_sensor_trigger(
    shell: &ShellApp,
    tokens: &Tokens,
    cx: &mut Context<ShellApp>,
) -> impl IntoElement {
    let open = shell.system_menu_entry == Some(MenuEntry::Sensors);
    let summary = sensor_indicators(shell.sensors.read(cx))
        .collect::<Vec<_>>()
        .join("  ");
    let mut widget =
        crate::theme::widget::status("sensor-menu", "System sensors").icon(IconName::Activity);
    if !summary.is_empty() {
        widget = widget.metadata(summary);
    }
    let widget = widget.build(tokens);
    emerge::trigger(
        "sensor-menu",
        cx,
        move |shell, bounds, window, cx| {
            shell.toggle_sensor_menu(
                emerge::OverlayAnchor::from_bar(bounds, window, cx, shell),
                cx,
            );
        },
        |click| {
            div()
                .id("sensor-menu-slot")
                .when(!open, |control| {
                    tooltip::attach(control, "sensors", "System sensors".into(), cx)
                })
                .child(widget.on_click(move |event, window, cx| click(event, window, cx)))
        },
    )
}

pub(in crate::ui) fn render_trigger(
    shell: &ShellApp,
    tokens: &Tokens,
    cx: &mut Context<ShellApp>,
) -> impl IntoElement {
    let (ink, _) = materials::bar_inks(tokens);
    let open = shell.system_menu_entry != Some(MenuEntry::Sensors)
        && (shell.system_menu_window.is_some() || shell.system_menu_request.is_some());
    // The volume indicator is an icon that follows the level, the mute
    // state, and an unavailable sink. The OSD pill shows the value when it
    // changes, so the bar keeps its width.
    let control = Control::Volume;
    let volume = control.enabled(shell).then(|| {
        let (symbol, value, muted) = control.reading(shell);
        let label = match (value, muted) {
            (_, true) => "Muted".to_owned(),
            (Some(value), false) => format!("{value}%"),
            (None, false) => "Unavailable".to_owned(),
        };
        div()
            .id(control.label())
            .h_full()
            .flex()
            .items_center()
            .aria_label(format!("{}: {label}", control.label()))
            .on_scroll(cx.listener(move |shell, event: &ScrollEvent, _, _| {
                shell.scroll_system_control(control, event);
            }))
            .child(crate::theme::icons::sized_icon(symbol, 18., ink).flex_shrink_0())
    });
    let date = shell.date(shell.shell_config.shell.date_display);
    let (network_symbol, network_label) = network_indicator(&shell.network_status);
    let control = materials::projective_control(
        "system-menu",
        tokens,
        if open {
            ControlState::Selected
        } else {
            ControlState::Resting
        },
    )
    .gap_2()
    .aria_label("System menu")
    .child(tooltip::attach(
        div()
            .id("network-status")
            .aria_label(network_label.clone())
            .child(crate::theme::icons::sized_icon(network_symbol, 18., ink).flex_shrink_0()),
        "network",
        network_label,
        cx,
    ))
    .children(
        shell
            .device_state()
            .battery()
            .filter(|battery| {
                shell.shell_config.shell.show_battery
                    && (battery.discharging || shell.shell_config.shell.always_show_battery_on_bar)
            })
            .map(|battery| {
                tooltip::attach(
                    battery_indicator("bar-battery", battery, ink),
                    "battery",
                    format!("Battery {}%", battery.percentage),
                    cx,
                )
            }),
    )
    .children(shell.clipboard_history_enabled().then(|| {
        div()
            .id("bar-clipboard")
            .aria_label("Clipboard history")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|shell, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let bounds = Bounds::new(
                        gpui::point(event.position.x - px(8.), px(4.)),
                        size(px(16.), px(28.)),
                    );
                    shell.toggle_clipboard_history(
                        emerge::OverlayAnchor::from_bar(bounds, window, cx, shell),
                        cx,
                    );
                }),
            )
            .child(crate::theme::icons::sized_icon(IconName::Clipboard, 18., ink).flex_shrink_0())
    }))
    .children(shell.shell_config.shell.show_tray.then(|| {
        div().flex().items_center().gap_1().children(
            shell
                .tray_dock
                .trays()
                .filter(|entry| entry.visible)
                .take(6)
                .map(|entry| tray_icon(shell, entry, ink)),
        )
    }))
    .children(volume)
    .children(shell.weather.as_ref().map(|weather| {
        let label = format!("Lima, {}, {}°C", weather.condition, weather.temperature);
        tooltip::attach(
            div()
                .id("bar-weather")
                .aria_label(label.clone())
                .child(format!("{}°C", weather.temperature)),
            "weather",
            label,
            cx,
        )
    }))
    .children(shell.shell_config.shell.show_lock_keys.then(|| {
        div().flex().items_center().gap_1().children(
            crate::services::lock_keys::labels(shell.lock_keys).map(|label| div().child(label)),
        )
    }))
    .child(
        div()
            .flex()
            .items_center()
            .gap_1()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(shell.time())
            .children(date),
    );
    emerge::trigger(
        "system-menu",
        cx,
        |shell, bounds, window, cx| {
            shell.toggle_system_menu(
                emerge::OverlayAnchor::from_bar(bounds, window, cx, shell),
                cx,
            );
        },
        |click| {
            div()
                .id("system-menu-slot")
                .child(materials::finish_projective_control(
                    control.on_click(move |event, window, cx| click(event, window, cx)),
                    tokens,
                ))
        },
    )
}

use crate::services::{
    status_notifier::MenuItem, tray_dock_state::TrayItemIdentity, tray_worker::TrayCommand,
};

pub(in crate::ui) struct TrayMenu {
    identity: TrayItemIdentity,
    parents: Vec<i32>,
    pub(in crate::ui) items: Option<Result<Vec<MenuItem>, crate::Failure>>,
}

impl ShellApp {
    fn request_tray_menu(&mut self, identity: TrayItemIdentity, parents: Vec<i32>) {
        self.tray_menu_request = self.tray_menu_request.wrapping_add(1);
        let parent = parents.last().copied().unwrap_or(0);
        let sent = self.tray_worker.as_ref().is_some_and(|worker| {
            worker
                .cmd_tx
                .send(TrayCommand::Menu(
                    self.tray_menu_request,
                    identity.clone(),
                    parent,
                ))
                .is_ok()
        });
        self.tray_menu = Some(TrayMenu {
            identity,
            parents,
            items: (!sent).then(|| Err(crate::Error::custom("Tray worker unavailable").into())),
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum MenuEntry {
    Controls,
    Settings,
    Sensors,
    Notifications,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DevicePage {
    Wifi,
    Bluetooth,
    Sound,
    Power,
}

impl DevicePage {
    fn icon(self) -> IconName {
        match self {
            Self::Wifi => IconName::Wifi,
            Self::Bluetooth => IconName::Bluetooth,
            Self::Sound => IconName::Volume2,
            Self::Power => IconName::Power,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Sound => "Sound",
            Self::Power => "Power",
        }
    }
}

struct Pairing {
    prompts: async_channel::Receiver<Option<Prompt>>,
    name: String,
    prompt: Option<Prompt>,
    input: Option<Entity<InputState>>,
    invalid: bool,
}

impl Drop for Pairing {
    fn drop(&mut self) {
        self.prompts.close();
    }
}

pub(in crate::ui) struct SystemMenu {
    pairing: Option<Pairing>,
    pub(super) shell: Entity<ShellApp>,
    focus: FocusHandle,
    /// Focus for the close button only. The root dialog div uses `focus`
    /// for its key handling, so sharing it here would make the button and
    /// the dialog claim the same focus target. A dedicated handle lets
    /// the button be focused and tabbed to independently.
    close_focus: FocusHandle,
    /// Reclaim the menu focus on the next render after a page opens,
    /// closes, or switches. Render does not reclaim on every frame:
    /// that would steal focus from a child input inside a subpage.
    reclaim_focus: bool,
    showing_notifications: bool,
    settings: Option<Entity<SettingsPanel>>,
    information: Option<Entity<DiagnosticsView>>,
    clipboard: Option<Entity<ClipboardHistoryView>>,
    showing_sensors: bool,
    pub(super) calendar: Option<calendar::Calendar>,
    pub(super) capture_page: Option<capture_tools::CapturePage>,
    device_page: DevicePage,
    quick_controls: Option<quick_controls::State>,
    quick_request: u64,
    quick_pending: bool,
    pub(super) devices: devices::Controls,
    confirm_logout: bool,
    pub(super) power_actions: power::Controls,
    motion: emerge::Emerge,
    page_motion: emerge::Emerge,

    /// Where each of the menu's own scrolling pages is scrolled to.
    scrolls: Scrolls,
    _observe_shell: Subscription,
}

/// The scroll handles of the menu's own pages. Each page brings the control
/// that takes the keyboard into view.
#[derive(Default)]
struct Scrolls {
    sensors: controls::PageScroll,
    home: controls::PageScroll,

    /// The level slider and position reached by the last pointer movement.
    level_pointer: Option<(String, Point<Pixels>)>,

    quick_controls: controls::PageScroll,
    notifications: controls::PageScroll,
    tray_menu: controls::PageScroll,
}

impl emerge::EmergeView for SystemMenu {
    fn motion(&mut self) -> &mut emerge::Emerge {
        &mut self.motion
    }
}

impl SystemMenu {
    fn new(
        shell: Entity<ShellApp>,
        entry: MenuEntry,
        motion: emerge::Emerge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let close_focus = cx.focus_handle();
        let observe_shell = cx.observe(&shell, |_, _, cx| cx.notify());
        let mut menu = Self {
            shell,
            focus,
            close_focus,
            reclaim_focus: false,
            showing_notifications: entry == MenuEntry::Notifications,
            settings: None,
            information: None,
            clipboard: None,
            showing_sensors: entry == MenuEntry::Sensors,
            calendar: None,
            capture_page: None,
            device_page: DevicePage::Power,
            pairing: None,
            quick_controls: None,
            quick_request: 0,
            quick_pending: false,
            devices: devices::Controls::default(),
            confirm_logout: false,
            power_actions: power::Controls::default(),
            motion: motion.without_pointer(),
            page_motion: emerge::Emerge::settled(),
            scrolls: Scrolls::default(),
            _observe_shell: observe_shell,
        };
        if entry == MenuEntry::Settings {
            menu.open_settings(window, cx);
        }
        menu
    }

    fn close(&self, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| shell.update(cx, |shell, cx| shell.retract_system_menu(false, cx)));
    }

    fn open_sensors(&mut self, bounds: Bounds<gpui::Pixels>, cx: &mut Context<Self>) {
        self.reclaim_focus = true;
        self.showing_sensors = true;
        self.page_motion = emerge::Emerge::new(Some(self.motion.local_origin(bounds.center())));
        cx.notify();
    }

    pub(in crate::ui) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reclaim_focus = true;
        let shell = self.shell.read(cx);
        let wallpaper = shell.wallpaper_runtime.settings().clone();
        let config = shell.shell_config.clone();
        let settings =
            cx.new(|cx| SettingsPanel::new(self.shell.clone(), window, cx, wallpaper, config));
        self.shell.update(cx, |shell, cx| {
            shell.settings_entity = Some(settings.clone());
            cx.notify();
        });
        self.settings = Some(settings);
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::ui) fn showing_information(&self) -> bool {
        self.information.is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn showing_clipboard(&self) -> bool {
        self.clipboard.is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn retracting(&self) -> bool {
        self.motion.retracting()
    }

    pub(in crate::ui) fn open_information(&mut self, cx: &mut Context<Self>) {
        self.reclaim_focus = true;
        self.information = Some(cx.new(|cx| DiagnosticsView::new(self.shell.clone(), cx)));
        cx.notify();
    }

    pub(in crate::ui) fn open_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reclaim_focus = true;
        self.clipboard =
            Some(cx.new(|cx| ClipboardHistoryView::new(self.shell.clone(), NAMESPACE, window, cx)));
        cx.notify();
    }

    pub(in crate::ui) fn back_to_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_settings = self.settings.take().is_some();
        if had_settings || self.showing_notifications || self.showing_sensors {
            self.shell.update(cx, |shell, cx| {
                if had_settings {
                    shell.settings_entity = None;
                }
                shell.system_menu_entry = Some(MenuEntry::Controls);
                cx.notify();
            });
        }
        self.information = None;
        self.clipboard = None;
        self.pairing = None;
        self.quick_controls = None;
        self.quick_pending = false;
        self.quick_request = self.quick_request.wrapping_add(1);
        self.devices.clear();
        self.confirm_logout = false;
        self.power_actions.clear();
        self.showing_sensors = false;
        self.calendar = None;
        self.capture_page = None;
        self.showing_notifications = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn open_notifications(&mut self, cx: &mut Context<Self>) {
        self.reclaim_focus = true;
        self.showing_notifications = true;
        self.shell.update(cx, |shell, cx| {
            shell.system_menu_entry = Some(MenuEntry::Notifications);
            cx.notify();
        });
        cx.notify();
    }

    fn sensor_readings(
        scroll: &controls::PageScroll,
        sensors: &crate::services::sensors::Sample,
        tokens: &Tokens,
    ) -> impl IntoElement + use<> {
        let (_, ink, secondary) = materials::frost_palette(tokens);
        let percent = |value: Option<u8>| value.map(|value| format!("{value}%"));
        let temperature = |value: Option<f32>| value.map(|value| format!("{value:.0} °C"));
        let usage = |reading: Option<(u64, u64)>| {
            reading.map(|(used, total)| {
                if total == 0 {
                    "Off".to_owned()
                } else {
                    format!("{} / {}", sensor_size(used), sensor_size(total))
                }
            })
        };
        let speed = |value: Option<u64>| value.map(|value| format!("{}/s", sensor_size(value)));
        let list = div()
            .id("sensor-readings")
            .min_h(px(0.))
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        let mut list = controls::reveal_focus(list, scroll, tokens);
        for (group, readings) in [
            (
                "CPU",
                [
                    ("Usage", percent(sensors.cpu)),
                    ("Temperature", temperature(sensors.cpu_temperature)),
                ],
            ),
            (
                "GPU",
                [
                    ("Usage", percent(sensors.gpu_busy)),
                    ("Temperature", temperature(sensors.gpu_temperature)),
                ],
            ),
            (
                "Memory",
                [
                    ("Used", usage(sensors.memory)),
                    ("Swap", usage(sensors.swap)),
                ],
            ),
            (
                "Network",
                [
                    ("Download", speed(sensors.receive)),
                    ("Upload", speed(sensors.transmit)),
                ],
            ),
        ] {
            list = list.child(
                div()
                    .mt_2()
                    .flex_shrink_0()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(group),
            );
            for (label, value) in readings {
                let row = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .min_h(px(tokens.controls.target))
                    .flex_shrink_0()
                    .child(div().text_color(ink).child(label))
                    .child(
                        div()
                            .text_color(if value.is_some() { ink } else { secondary })
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(value.unwrap_or_else(|| "Unavailable".to_owned())),
                    );
                list = list.child(row);
            }
        }
        list
    }

    fn open_quick_controls(
        &mut self,
        page: DevicePage,
        bounds: Bounds<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.reclaim_focus = true;
        self.device_page = page;
        self.scrolls.quick_controls = controls::PageScroll::default();
        self.quick_controls = Some(quick_controls::State::default());
        self.confirm_logout = false;
        self.page_motion = emerge::Emerge::new(Some(self.motion.local_origin(bounds.center())));
        if page == DevicePage::Sound {
            self.request_audio(None, cx);
            cx.notify();
            return;
        }
        self.request_quick_controls(None, cx);
        if page == DevicePage::Power {
            self.read_power_actions(cx);
        }
    }

    fn request_quick_controls(
        &mut self,
        action: Option<quick_controls::Action>,
        cx: &mut Context<Self>,
    ) {
        if self.quick_pending {
            return;
        }
        self.quick_pending = true;
        self.quick_request = self.quick_request.wrapping_add(1);
        let request = self.quick_request;
        let (mishap, logout) = match &action {
            Some(quick_controls::Action::Session(quick_controls::SessionAction::Lock)) => {
                (Some(crate::ui::osd::Mishap::LockSession), None)
            }
            Some(quick_controls::Action::Session(quick_controls::SessionAction::LogOut)) => {
                let shell = self.shell.read(cx);
                let logout = shell
                    .session
                    .is_rcomp()
                    .then(|| shell.session.logout(shell.availability.command_session()));
                (Some(crate::ui::osd::Mishap::LogOut), logout)
            }
            _ => (None, None),
        };
        let update = cx.background_executor().spawn(async move {
            if let Some(logout) = logout {
                logout.await?;
                Ok((None, None))
            } else {
                quick_controls::run(action).await
            }
        });
        cx.spawn(async move |view, cx| {
            let result = update.await;
            let _ = view.update(cx, |view, cx| {
                if view.quick_request != request {
                    return;
                }
                view.pairing = None;
                view.quick_pending = false;
                let error = match result {
                    Ok((state, error)) => {
                        if view.quick_controls.is_some()
                            && let Some(state) = state
                        {
                            let wifi_changed = view
                                .quick_controls
                                .as_ref()
                                .is_none_or(|previous| previous.wifi != state.wifi);
                            if view.device_page == DevicePage::Wifi
                                && wifi_changed
                                && state.wifi == Some(true)
                            {
                                view.request_wifi(None, cx);
                            }
                            view.quick_controls = Some(state);
                        }
                        error
                    }
                    Err(error) => Some(error),
                };
                if let Some(error) = error {
                    view.shell.update(cx, |shell, cx| {
                        if let Some(mishap) = mishap {
                            shell.osd.fail(mishap, error, &mut shell.failure_history);
                        } else {
                            shell.failure_history.record("Read system controls", &error);
                        }
                        cx.notify();
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pair(
        &mut self,
        path: zbus::zvariant::OwnedObjectPath,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if self.quick_pending {
            return;
        }
        let (tx, rx) = async_channel::bounded(16);
        self.pairing = Some(Pairing {
            prompts: rx.clone(),
            name,
            prompt: None,
            input: None,
            invalid: false,
        });
        self.request_quick_controls(Some(quick_controls::Action::Pair(path, tx)), cx);
        let request = self.quick_request;
        cx.spawn(async move |view, cx| {
            while let Ok(prompt) = rx.recv().await {
                let current = view.update(cx, |view, cx| {
                    if view.quick_request != request {
                        return false;
                    }
                    let Some(pairing) = &mut view.pairing else {
                        return false;
                    };
                    if pairing.prompts.is_closed() {
                        return false;
                    }
                    pairing.prompt = prompt;
                    pairing.input = None;
                    pairing.invalid = false;
                    cx.notify();
                    true
                });
                if !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn answer_pairing(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(pairing) = &mut self.pairing else {
            return;
        };
        if accept
            && let Some(prompt) = &pairing.prompt
            && let Some(answer) = &prompt.answer
        {
            let value = pairing
                .input
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default();
            if prompt.input.is_some_and(|kind| !kind.accepts(&value)) {
                pairing.invalid = true;
                cx.notify();
                return;
            }
            let _ = answer.try_send(value);
        }
        // Dropping the reply channel rejects an unanswered prompt.
        pairing.prompt = None;
        pairing.input = None;
        pairing.invalid = false;
        cx.notify();
    }

    fn pairing_panel(
        &self,
        pairing: &Pairing,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(format!("Pairing with {}", pairing.name));
        if pairing
            .prompt
            .as_ref()
            .is_none_or(|prompt| prompt.answer.is_none())
        {
            if let Some(prompt) = &pairing.prompt {
                panel = panel.child(prompt.message.clone());
            }
            if pairing.prompts.is_closed() {
                return panel.child("Cancelling pairing…");
            }
            return panel.child(button::button(
                "cancel-pairing",
                "Cancel pairing",
                "Cancel pairing",
                None,
                true,
                tokens,
                cx.listener(|view, _, _, cx| {
                    if let Some(pairing) = &view.pairing {
                        pairing.prompts.close();
                    }
                    cx.notify();
                }),
            ));
        }
        let Some(prompt) = &pairing.prompt else {
            return panel;
        };
        panel = panel.child(prompt.message.clone());
        if let Some(input) = &pairing.input {
            input.update(cx, |state, cx| state.set_tokens(tokens, cx));
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            panel = panel.child(
                controls::field(gpui::ElementId::View(input.entity_id()), focused, tokens)
                    .flex()
                    .items_center()
                    .h(px(tokens.controls.target.max(34.)))
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(Input::new(input).appearance(false).with_tokens(tokens)),
                    ),
            );
        }
        if pairing.invalid {
            panel = panel.child("Check the code and try again.");
        }
        if prompt.answer.is_some() {
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(button::button(
                        "decline-pairing",
                        "Decline",
                        "Decline",
                        None,
                        true,
                        tokens,
                        cx.listener(|view, _, _, cx| view.answer_pairing(false, cx)),
                    ))
                    .child(button::styled(
                        "confirm-pairing",
                        "Confirm",
                        "Confirm",
                        button::Tone::Accent.style(tokens),
                        None,
                        true,
                        tokens,
                        cx.listener(|view, _, _, cx| view.answer_pairing(true, cx)),
                    )),
            );
        }
        panel
    }

    fn bluetooth_devices(
        &self,
        state: &quick_controls::State,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use quick_controls::{Action, DeviceAction, RadioOrPower};

        let enabled = !self.quick_pending;
        let scan = button::button(
            "scan-bluetooth",
            "Scan for devices",
            "Scan for devices",
            None,
            enabled,
            tokens,
            cx.listener(|view, _, _, cx| {
                view.request_quick_controls(Some(Action::RadioOrPower(RadioOrPower::Scan)), cx);
            }),
        );
        let mut list = div().flex().flex_col().gap_1().child(scan);
        if enabled && state.devices.is_empty() {
            list = list.child("No Bluetooth devices found");
        }
        for device in &state.devices {
            let (label, action) = if device.connected {
                ("Disconnect", Some(DeviceAction::Disconnect))
            } else if device.paired {
                ("Connect", Some(DeviceAction::Connect))
            } else {
                ("Pair", None)
            };
            let path = device.path.clone();
            let name = device.name.clone();
            let mut row = Row::new(format!("bluetooth-{}", path.as_str()), device.name.clone())
                .aria_label(format!("{label} {}", device.name))
                .trailing_label(label);
            if enabled {
                row = row.on_click(cx.listener(move |view, _, _, cx| {
                    let Some(action) = action else {
                        view.pair(path.clone(), name.clone(), cx);
                        return;
                    };
                    view.request_quick_controls(
                        Some(Action::RadioOrPower(RadioOrPower::Device(
                            path.clone(),
                            action,
                        ))),
                        cx,
                    );
                }));
            }
            list = list.child(row.build(tokens));
        }
        list
    }

    fn quick_controls(
        &self,
        window: &Window,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (_, _, secondary) = materials::frost_palette(tokens);
        let list = div()
            .id("system-quick-controls")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        // A scrolling list clips its rows, so it keeps a focus ring's room
        // around them, and it brings the row that takes the keyboard into
        // view.
        let list = controls::ring_room(list, controls::FocusShape::Rectangle, tokens);
        let mut list = controls::reveal_focus(list, &self.scrolls.quick_controls, tokens);
        if let Some(pairing) = &self.pairing {
            return list.child(self.pairing_panel(pairing, tokens, window, cx));
        }
        if let Some(state) = &self.quick_controls {
            let pending = self.quick_pending;
            if let Some((id, label, enabled)) = match self.device_page {
                DevicePage::Wifi => Some(("wifi", "Wi-Fi", state.wifi)),
                DevicePage::Bluetooth => Some(("bluetooth", "Bluetooth", state.bluetooth)),
                _ => None,
            } {
                let value = match enabled {
                    Some(true) if id == "wifi" => match &self.shell.read(cx).network_status {
                        NetworkStatus::Connected {
                            name,
                            kind: ConnectionKind::Wifi(Some(strength)),
                        } => format!("{name} · {strength}%"),
                        _ => "On".into(),
                    },
                    Some(true) => format!(
                        "{} connected",
                        state
                            .devices
                            .iter()
                            .filter(|device| device.connected)
                            .count()
                    ),
                    Some(false) => "Off".into(),
                    None => "Unavailable".into(),
                };
                let current = enabled == Some(true);
                let clickable =
                    enabled.filter(|_| !pending && (id != "wifi" || !self.devices.wifi_pending()));
                if let Some(enabled) = clickable {
                    let radio = toggle::row(id, format!("{label} · {value}"), current, tokens)
                        .aria_label(format!("{label}, {value}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let action = if id == "wifi" {
                                quick_controls::RadioOrPower::Wifi(!enabled)
                            } else {
                                quick_controls::RadioOrPower::Bluetooth(!enabled)
                            };
                            view.request_quick_controls(
                                Some(quick_controls::Action::RadioOrPower(action)),
                                cx,
                            );
                        }));
                    list = list.child(radio);
                } else if enabled.is_some() {
                    let radio = toggle::row(id, format!("{label} · {value}"), current, tokens)
                        .aria_label(format!("{label}, {value}"));
                    list = list.child(controls::block_panel_press(radio));
                } else {
                    list = list.child(
                        Row::new(id, format!("{label} · {value}"))
                            .role(Role::Switch)
                            .aria_label(format!("{label}, {value}"))
                            .aria_toggled(false)
                            .disabled(true)
                            .build(tokens),
                    );
                }
                if id == "wifi" && enabled == Some(true) {
                    list = list.child(self.wifi_controls(tokens, cx));
                }
            }
            if self.device_page == DevicePage::Sound {
                return list.child(self.audio_controls(tokens, cx));
            }
            if self.device_page == DevicePage::Bluetooth && state.bluetooth == Some(true) {
                list = list.child(self.bluetooth_devices(state, tokens, cx));
            }
            if self.device_page == DevicePage::Power {
                list = list.child(
                    div()
                        .mt_2()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Power profile"),
                );
                if state.profiles.is_empty() && !pending {
                    list = list.child(
                        div()
                            .text_color(secondary)
                            .child("Power profiles unavailable"),
                    );
                }
                for profile in &state.profiles {
                    let name = match profile.as_str() {
                        "balanced" => "Balanced",
                        "power-saver" => "Power Saver",
                        "performance" => "Performance",
                        _ => profile,
                    };
                    let selected = state.power.as_ref() == Some(profile);
                    let profile_id = profile.clone();
                    let mut entry = Row::new(format!("power-{profile}"), name.to_owned())
                        .selected(selected)
                        .aria_selected(selected);
                    if selected {
                        entry = entry.trailing_label("Active");
                    }
                    if !selected && !pending {
                        entry = entry.on_click(cx.listener(move |view, _, _, cx| {
                            view.request_quick_controls(
                                Some(quick_controls::Action::RadioOrPower(
                                    quick_controls::RadioOrPower::Power(profile_id.clone()),
                                )),
                                cx,
                            );
                        }));
                    }
                    list = list.child(entry.build(tokens));
                }
            }
        }
        if self.quick_pending {
            list = list.child(
                div()
                    .text_color(secondary)
                    .child("Reading system settings…"),
            );
        }
        if self.device_page == DevicePage::Power {
            list = list
                .child(
                    div()
                        .mt_2()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Session"),
                )
                .child(self.session_actions(tokens, cx))
                .child(
                    div()
                        .mt_2()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("System"),
                )
                .child(self.system_power_actions(tokens, cx));
        }
        list
    }

    fn session_actions(&self, tokens: &Tokens, cx: &mut Context<Self>) -> gpui::Div {
        let logout_enabled = !self.quick_pending && !self.confirm_logout;
        let mut actions = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().debug_selector(|| "lock-session".to_owned()).child({
                    let lock_ink = materials::to_rgba(button::Tone::Accent.ink(tokens));
                    let lock_icon_size = tokens.meniscus().droplet.label.icon;
                    let lock_content = div()
                        .flex()
                        .items_center()
                        .gap(px(tokens.meniscus().droplet.label.gap))
                        .child(meniscus_ui::icons::sized_icon(
                            IconName::Lock,
                            lock_icon_size,
                            lock_ink,
                        ))
                        .child("Lock");
                    button::styled(
                        "lock-session",
                        "Lock",
                        lock_content,
                        button::Tone::Accent.style(tokens),
                        None,
                        true,
                        tokens,
                        cx.listener(|view, _, _, cx| {
                            view.confirm_logout = false;
                            view.request_quick_controls(
                                Some(quick_controls::Action::Session(
                                    quick_controls::SessionAction::Lock,
                                )),
                                cx,
                            );
                        }),
                    )
                }))
                .when(self.quick_controls.is_none(), |row| {
                    row.child(self.utilities(tokens, cx))
                })
                .child(div().child(button::styled(
                    "logout-session",
                    "Log Out",
                    "Log Out",
                    button::Tone::Danger.style(tokens),
                    None,
                    logout_enabled,
                    tokens,
                    cx.listener(|view, _, _, cx| {
                        view.confirm_logout = true;
                        cx.notify();
                    }),
                ))),
        );
        if self.confirm_logout {
            actions = actions.child(
                div()
                    .flex()
                    .gap_2()
                    .child(button::styled(
                        "cancel-logout",
                        "Cancel",
                        "Cancel",
                        button::Tone::Neutral.style(tokens),
                        None,
                        true,
                        tokens,
                        cx.listener(|view, _, _, cx| {
                            view.confirm_logout = false;
                            cx.notify();
                        }),
                    ))
                    .child(button::styled(
                        "confirm-logout",
                        "Confirm Log Out",
                        "Confirm Log Out",
                        button::Tone::Danger.style(tokens),
                        None,
                        !self.quick_pending,
                        tokens,
                        cx.listener(|view, _, _, cx| {
                            view.confirm_logout = false;
                            view.request_quick_controls(
                                Some(quick_controls::Action::Session(
                                    quick_controls::SessionAction::LogOut,
                                )),
                                cx,
                            );
                        }),
                    )),
            );
        }
        actions
    }

    #[expect(clippy::disallowed_methods, reason = "legacy: lane 9")]
    fn notifications(&self, tokens: &Tokens, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shell = self.shell.read(cx);
        let (_, _, secondary) = materials::frost_palette(tokens);
        let count = shell.notification_unread_count();
        let dnd = shell.notification_dnd;
        let coord = shell
            .notification_coordinator
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entries: Vec<_> = coord.state().tracked_notifications().cloned().collect();
        drop(coord);

        let list = div()
            .id("notifications-list")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let list = controls::ring_room(list, controls::FocusShape::Rectangle, tokens);
        let mut list = controls::reveal_focus(list, &self.scrolls.notifications, tokens);
        if entries.is_empty() {
            list = list.child(div().p_3().text_color(secondary).child("No notifications"));
        }
        for tracked in entries {
            let notice = tracked.notification;
            let id = notice.id().clone();
            let serial = id.serial();
            let actions = tracked.close_reason.is_none().then(|| {
                let version = tracked.version;
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(notice.actions().iter().map(|action| {
                        let shell = self.shell.clone();
                        let id = id.clone();
                        let key = action.key.clone();
                        let label = if action.label.is_empty() {
                            "Open".to_owned()
                        } else {
                            action.label.clone()
                        };
                        button::button(
                            format!("notification-action-{serial}-{key}"),
                            label.clone(),
                            label,
                            None,
                            true,
                            tokens,
                            move |_, _, cx| {
                                shell.update(cx, |shell, cx| {
                                    shell.invoke_notification_action(
                                        id.clone(),
                                        version,
                                        key.clone(),
                                        cx,
                                    );
                                });
                            },
                        )
                    }))
            });
            let app = notice.app_name().to_owned();
            let summary = notice.summary().to_owned();
            let body = notice.body().to_owned();
            let shell = self.shell.clone();
            let dismiss = cx.listener(move |_, _, _, cx| {
                shell.update(cx, |shell, _| {
                    shell
                        .notification_coordinator
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .state_mut()
                        .close(
                            &id,
                            crate::services::notification_state::CloseReason::DismissedByUser,
                        );
                });
                cx.notify();
            });
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .flex_shrink_0()
                    .rounded(px(tokens.inset_radius()))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .truncate()
                                    .text_color(secondary)
                                    .text_size(px(12.))
                                    .child(app),
                            )
                            .child(button::button(
                                format!("dismiss-{serial}"),
                                "Dismiss",
                                "Dismiss",
                                None,
                                true,
                                tokens,
                                dismiss,
                            )),
                    )
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child(summary),
                    )
                    .when(!body.is_empty(), |row| {
                        row.child(div().text_size(px(13.)).child(body))
                    })
                    .children(actions),
            );
        }
        let shell = self.shell.clone();
        let mark_read = cx.listener(move |_, _, _, cx| {
            shell.update(cx, |shell, _| {
                shell
                    .notification_coordinator
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .state_mut()
                    .mark_all_read();
            });
            cx.notify();
        });
        let shell = self.shell.clone();
        let toggle_dnd = cx.listener(move |_, _, _, cx| {
            shell.update(cx, |shell, cx| shell.toggle_notification_dnd(cx));
        });
        div()
            .min_h(px(0.))
            .flex_1()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                toggle::row("notification-dnd", "Do Not Disturb", dnd, tokens).on_click(toggle_dnd),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(secondary).child(format!("{count} unread")))
                    .children((count > 0).then(|| {
                        button::button(
                            "mark-all-read",
                            "Mark all read",
                            "Mark all read",
                            None,
                            true,
                            tokens,
                            mark_read,
                        )
                    })),
            )
            .child(list)
    }

    fn shortcuts_and_tray(&self, tokens: &Tokens, cx: &mut Context<Self>) -> gpui::Div {
        let (_, ink, _) = materials::frost_palette(tokens);
        let shell = self.shell.read(cx);
        let mut devices = div().w_full().flex().items_center().gap_1();
        for (id, page) in [
            ("show-wifi", DevicePage::Wifi),
            ("show-bluetooth", DevicePage::Bluetooth),
            ("show-sound", DevicePage::Sound),
            ("show-quick-controls", DevicePage::Power),
        ] {
            let (symbol, description) = match page {
                DevicePage::Wifi => network_indicator(&shell.network_status),
                DevicePage::Power if shell.shell_config.shell.show_battery => shell
                    .device_state()
                    .battery()
                    .map(|battery| {
                        (
                            battery_icon(battery),
                            format!("Battery {}%", battery.percentage),
                        )
                    })
                    .unwrap_or_else(|| (page.icon(), page.title().to_owned())),
                DevicePage::Sound if Control::Volume.enabled(shell) => {
                    let (symbol, level, muted) = Control::Volume.reading(shell);
                    let description = match (muted, level) {
                        (true, _) => "Muted".to_owned(),
                        (_, Some(value)) => format!("Volume {value}%"),
                        _ => page.title().to_owned(),
                    };
                    (symbol, description)
                }
                _ => (page.icon(), page.title().to_owned()),
            };
            let secondary = (description != page.title()).then_some(description.clone());
            let label = if description == page.title() {
                description
            } else {
                format!("{} · {description}", page.title())
            };
            let tip = label.clone();
            let tip_tokens = tokens.clone();
            devices = devices.child(div().flex_1().min_w(px(0.)).child(emerge::trigger(
                id,
                cx,
                move |view, bounds, _, cx| view.open_quick_controls(page, bounds, cx),
                |click| {
                    let mut tile = Row::new(id, page.title())
                        .full_width(true)
                        .stacked(true)
                        .leading_icon(symbol)
                        .aria_label(label.clone())
                        .on_click(move |event, window, cx| click(event, window, cx));
                    if let Some(description) = secondary.clone() {
                        tile = tile.secondary(description);
                    }
                    div()
                        .id(format!("tip-{id}"))
                        .tooltip(move |_, cx| tooltip::inline(tip.clone(), &tip_tokens, cx))
                        .child(tile.build(tokens))
                        .into_any_element()
                },
            )));
        }
        let tools = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_1()
            .child(emerge::trigger(
                "show-system-sensors",
                cx,
                |view, bounds, _, cx| view.open_sensors(bounds, cx),
                |click| {
                    button::button(
                        "show-system-sensors",
                        "System sensors",
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(icon(IconName::Activity, ink).flex_shrink_0())
                            .child("Sensors"),
                        None,
                        true,
                        tokens,
                        move |event, window, cx| click(event, window, cx),
                    )
                },
            ))
            .child(emerge::trigger(
                "show-capture-tools",
                cx,
                |view, bounds, _, cx| {
                    view.page_motion =
                        emerge::Emerge::new(Some(view.motion.local_origin(bounds.center())));
                    view.open_capture_tools(cx);
                },
                |click| {
                    let label = if matches!(
                        shell.screenshot_job,
                        Some(capture_tools::CaptureJob::Recording { .. })
                    ) {
                        "Recording"
                    } else {
                        "Capture"
                    };
                    button::button(
                        "show-capture-tools",
                        label,
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(icon(IconName::Camera, ink).flex_shrink_0())
                            .child(label),
                        None,
                        true,
                        tokens,
                        move |event, window, cx| click(event, window, cx),
                    )
                },
            ))
            .child(emerge::trigger(
                "show-accessibility",
                cx,
                |view, bounds, window, cx| {
                    view.open_settings(window, cx);
                    if let Some(settings) = &view.settings {
                        settings.update(cx, |settings, cx| settings.open_appearance(cx));
                    }
                    view.page_motion =
                        emerge::Emerge::new(Some(view.motion.local_origin(bounds.center())));
                    cx.notify();
                },
                |click| {
                    let tip_tokens = tokens.clone();
                    div()
                        .id("tip-accessibility")
                        .tooltip(move |_, cx| {
                            tooltip::inline("Accessibility".into(), &tip_tokens, cx)
                        })
                        .child(button::button(
                            "show-accessibility",
                            "Accessibility",
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(icon(IconName::Accessibility, ink).flex_shrink_0())
                                .child("Accessibility"),
                            None,
                            true,
                            tokens,
                            move |event, window, cx| click(event, window, cx),
                        ))
                        .into_any_element()
                },
            ));

        let awake = shell.keep_awake.is_some();
        let pending = shell.keep_awake_pending;
        let awake_label = if pending {
            "Keep Awake · Starting…"
        } else if awake {
            "Keep Awake · On"
        } else {
            "Keep Awake"
        };
        let awake_row = div().flex().justify_between().items_center().gap_1().child(
            toggle::row("keep-awake", awake_label, awake, tokens).on_click(cx.listener(
                |view, _, _, cx| {
                    view.shell
                        .update(cx, |shell, cx| shell.toggle_keep_awake(cx));
                },
            )),
        );

        let layout = shell
            .keyboard_layout()
            .filter(|layout| shell.shell_config.shell.show_keyboard_layout && !layout.is_empty());
        let awake_row = awake_row.when_some(layout, |row, layout| {
            let label = format!("Switch keyboard layout, current layout {layout}");
            row.child(button::button(
                "system-keyboard-layout",
                label.clone(),
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w(px(0.))
                    .child(icon(IconName::Keyboard, ink).flex_shrink_0())
                    .child(div().min_w(px(0.)).truncate().child(layout.to_owned())),
                None,
                true,
                tokens,
                cx.listener(|view, _, _, cx| {
                    view.shell.update(cx, |shell, cx| {
                        shell.next_keyboard_layout();
                        cx.notify();
                    })
                }),
            ))
        });
        let mut groups = div()
            .flex()
            .flex_shrink_0()
            .flex_col()
            .gap_2()
            .child(devices)
            .child(div().h(px(1.)).bg(materials::bar_edge(tokens)))
            .child(tools)
            .child(awake_row);
        if shell.shell_config.shell.show_tray && shell.tray_dock.trays().any(|entry| entry.visible)
        {
            let mut row = div().flex().flex_wrap().items_center().gap_1();
            for entry in shell.tray_dock.trays().filter(|entry| entry.visible) {
                let identity = entry.identity();
                let title = entry
                    .title
                    .as_ref()
                    .or(entry.tooltip.as_ref())
                    .cloned()
                    .unwrap_or_else(|| identity.bus_name.clone());
                let image = tray_icon(shell, entry, ink);
                let menu_only = entry.menu_only;
                let right = identity.clone();
                let id = format!("tray-{}{}", identity.bus_name, identity.object_path);
                let tip_tokens = tokens.clone();
                let tip = title.clone();
                row = row.child(
                    div()
                        .id(format!("tip-{id}"))
                        .tooltip(move |_, cx| tooltip::inline(tip.clone(), &tip_tokens, cx))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |view, _, _, cx| {
                                view.shell.update(cx, |shell, cx| {
                                    shell.request_tray_menu(right.clone(), Vec::new());
                                    cx.notify();
                                });
                            }),
                        )
                        .child(materials::finish_projective_control(
                            materials::projective_control(
                                id.clone(),
                                tokens,
                                ControlState::Resting,
                            )
                            .aria_label(title)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.shell.update(cx, |shell, cx| {
                                    if menu_only {
                                        shell.request_tray_menu(identity.clone(), Vec::new());
                                    } else {
                                        shell.activate_tray_item(identity.clone());
                                    }
                                    cx.notify();
                                });
                            }))
                            .child(image),
                            tokens,
                        )),
                );
            }
            groups = groups.child(row);
        }
        groups
    }

    fn tray_menu(&self, tokens: &Tokens, cx: &mut Context<Self>) -> gpui::Div {
        let shell = self.shell.read(cx);
        let Some(menu) = &shell.tray_menu else {
            return div();
        };
        let identity = menu.identity.clone();
        let parents = menu.parents.clone();
        let history = parents.clone();
        let back = identity.clone();
        let (_, ink, _) = materials::frost_palette(tokens);
        let list = div()
            .id("tray-menu-list")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        let list = controls::ring_room(list, controls::FocusShape::Rectangle, tokens);
        let back_button = button::button(
            "tray-menu-back",
            "Back",
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(icon(IconName::ArrowLeft, ink).flex_shrink_0())
                .child("Back"),
            None,
            true,
            tokens,
            cx.listener(move |view, _, _, cx| {
                view.shell.update(cx, |shell, cx| {
                    let mut previous = history.clone();
                    if previous.pop().is_some() {
                        shell.request_tray_menu(back.clone(), previous);
                    } else {
                        shell.tray_menu = None;
                    }
                    cx.notify();
                });
            }),
        );
        let mut list =
            controls::reveal_focus(list, &self.scrolls.tray_menu, tokens).child(back_button);
        match &menu.items {
            None => list = list.child("Loading menu…"),
            Some(Err(message)) => list = list.child(message.to_string()),
            Some(Ok(items)) if items.is_empty() => list = list.child("No menu entries"),
            Some(Ok(items)) => {
                for item in items {
                    if item.separator {
                        list = list.child(
                            div()
                                .h(px(1.))
                                .flex_shrink_0()
                                .bg(materials::bar_edge(tokens)),
                        );
                        continue;
                    }
                    let target = identity.clone();
                    let path = parents.clone();
                    let id = item.id;
                    let submenu = item.submenu;
                    let label = format!(
                        "{}{}{}",
                        match item.checked {
                            Some(true) => "✓ ",
                            Some(false) => "○ ",
                            None => "",
                        },
                        item.label,
                        if submenu { " ›" } else { "" }
                    );
                    let mut entry =
                        Row::new(format!("tray-menu-{id}"), label).disabled(!item.enabled);
                    if item.enabled {
                        entry = entry.on_click(cx.listener(move |view, _, _, cx| {
                            view.shell.update(cx, |shell, cx| {
                                if submenu {
                                    let mut path = path.clone();
                                    path.push(id);
                                    shell.request_tray_menu(target.clone(), path);
                                } else {
                                    if let Some(worker) = &shell.tray_worker {
                                        let _ = worker
                                            .cmd_tx
                                            .send(TrayCommand::Choose(target.clone(), id));
                                    }
                                    shell.tray_menu = None;
                                }
                                cx.notify();
                            });
                        }));
                    }
                    list = list.child(entry.build(tokens));
                }
            }
        }
        div().flex_1().min_h(px(0.)).flex().flex_col().child(list)
    }

    fn utilities(&self, tokens: &Tokens, cx: &Context<Self>) -> gpui::Div {
        let shell = self.shell.read(cx);
        let (_, ink, _) = materials::frost_palette(tokens);
        let mut row = div().flex().items_center().gap_1();
        for (id, label, symbol) in [
            ("information", "Information", IconName::Info),
            ("overview", "Overview", IconName::LayoutDashboard),
            ("clipboard", "Clipboard history", IconName::Clipboard),
        ] {
            if id == "clipboard" && !shell.clipboard_history_enabled() {
                continue;
            }
            row = row.child(emerge::trigger(
                id,
                cx,
                move |view, bounds, window, cx| {
                    match id {
                        "information" => view.open_information(cx),
                        "clipboard" => view.open_clipboard(window, cx),
                        _ => {
                            let shell = view.shell.clone();
                            cx.defer(move |cx| {
                                shell.update(cx, |shell, cx| shell.toggle_overview(cx))
                            });
                            return;
                        }
                    }
                    view.page_motion =
                        emerge::Emerge::new(Some(view.motion.local_origin(bounds.center())));
                    cx.notify();
                },
                |click| {
                    let tip_tokens = tokens.clone();
                    let tip = label.to_owned();
                    div()
                        .id(format!("tip-{id}"))
                        .tooltip(move |_, cx| tooltip::inline(tip.clone(), &tip_tokens, cx))
                        .child(button::icon_button(
                            id,
                            label,
                            icon(symbol, ink).flex_shrink_0(),
                            None,
                            true,
                            tokens,
                            move |event, window, cx| click(event, window, cx),
                        ))
                        .into_any_element()
                },
            ));
        }
        row
    }

    fn row(
        &self,
        control: Control,
        output: Option<&str>,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let shell_state = self.shell.read(cx);
        let (symbol, mut value, muted) = control.reading(shell_state);
        let mut name = control.label().to_owned();
        let mut checking = false;
        let mut title = name.clone();
        let mut software = false;
        let mut hdr_nits = None;
        if let Some(output) = output {
            // Keep the connector in the control ID so focus and drag state
            // follow the same display when the set of outputs changes.
            name = format!("Brightness · {output}");
            let reading = shell_state.display_brightness.get(output);
            checking = reading.is_none();
            value = reading
                .and_then(|reading| reading.as_ref().ok())
                .map(|reading| {
                    software = reading.software;
                    hdr_nits = reading.hdr_nits;
                    reading.percent
                });
            if shell_state.output_router.outputs().count() > 1 {
                let kind = |connector: &str| match connector.split('-').next() {
                    Some("eDP" | "LVDS" | "DSI") => "Built-in display",
                    Some("HDMI") => "HDMI display",
                    Some("DP") => "DisplayPort display",
                    _ => "Display",
                };
                let family = kind(output);
                let mut matches = shell_state
                    .output_router
                    .outputs()
                    .filter(|route| kind(route.name()) == family)
                    .peekable();
                let ordinal = matches
                    .position(|route| route.name() == output)
                    .unwrap_or_default()
                    + 1;
                title = if ordinal > 1 || matches.peek().is_some() {
                    format!("{family} {ordinal}")
                } else {
                    family.to_owned()
                };
            }
        }
        let label = match (value, muted, hdr_nits) {
            (_, true, _) => "Muted".to_owned(),
            (_, false, Some(nits)) => format!("{nits} nits"),
            (Some(value), false, None) => format!("{value}%"),
            (None, false, None) if checking => "Checking…".to_owned(),
            (None, false, None) => "Unavailable".to_owned(),
        };
        let accessible_name = if hdr_nits.is_some() {
            format!("SDR white level · {title}")
        } else if software {
            format!("Software {title}")
        } else if output.is_some() && title != control.label() {
            format!("Brightness · {title}")
        } else {
            title.clone()
        };
        let scroll_output = output.map(str::to_owned);
        let change_output = output.map(str::to_owned);
        let change = cx.listener(move |view, percent: &u8, _, cx| {
            view.shell.update(cx, |shell, _| {
                if let Some(output) = &change_output {
                    shell.set_display_brightness(output, *percent);
                } else {
                    match control {
                        Control::Volume => shell.set_volume(*percent),
                        Control::Brightness => shell.set_brightness(*percent),
                    }
                }
            });
            cx.notify();
        });
        let on_change = move |percent: u8, window: &mut Window, cx: &mut App| {
            change(&percent, window, cx);
        };
        let slider_id = format!("{name}-slider");
        let slider = slider::slider(slider_id.clone(), accessible_name, value, on_change, tokens)
            .when(value.is_some(), |slider| {
                let pointed_slider = slider_id.clone();
                slider
                    .on_mouse_move(
                        cx.listener(move |view, event: &gpui::MouseMoveEvent, _, _| {
                            view.scrolls.level_pointer =
                                Some((pointed_slider.clone(), event.position));
                        }),
                    )
                    .on_scroll(cx.listener(move |view, event: &ScrollEvent, _, cx| {
                        // Scrolling can bring the track under a stationary pointer.
                        // Wait for a pointer move onto that track before adjusting it.
                        if !view
                            .scrolls
                            .level_pointer
                            .as_ref()
                            .is_some_and(|(id, position)| {
                                *id == slider_id && *position == event.position
                            })
                        {
                            return;
                        }
                        cx.stop_propagation();
                        view.shell.update(cx, |shell, _| {
                            if let Some(output) = &scroll_output {
                                let scroll = shell
                                    .system_scroll
                                    .display_brightness
                                    .entry(output.clone())
                                    .or_default();
                                let steps = scroll.push(event.delta, Instant::now());
                                shell.adjust_display_brightness(output, steps);
                            } else {
                                shell.scroll_system_control(control, event);
                            }
                        });
                        cx.notify();
                    }))
            });
        let page_label = match control {
            Control::Volume => "Open sound settings".to_owned(),
            Control::Brightness => format!("Open display settings for {title}"),
        };
        let header = level::header(symbol, title.clone(), label, tokens);
        emerge::trigger(
            &format!("{name}-details"),
            cx,
            move |view, bounds, window, cx| match control {
                Control::Volume => view.open_quick_controls(DevicePage::Sound, bounds, cx),
                Control::Brightness => {
                    view.open_settings(window, cx);
                    if let Some(settings) = &view.settings {
                        settings.update(cx, |panel, cx| panel.open_displays(cx));
                    }
                    view.page_motion =
                        emerge::Emerge::new(Some(view.motion.local_origin(bounds.center())));
                    cx.notify();
                }
            },
            |click| {
                level::Well::new(name.clone())
                    .aria_label(page_label)
                    .on_click(move |event, window, cx| click(event, window, cx))
                    .child(header)
                    .child(slider)
                    .build(tokens)
            },
        )
    }
}

fn sensor_size(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GiB", bytes as f64 / (1_u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{:.1} MiB", bytes as f64 / (1_u64 << 20) as f64)
    } else if bytes >= 1 << 10 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}

impl Render for SystemMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(pairing) = &mut self.pairing
            && pairing
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.input.is_some())
            && pairing.input.is_none()
        {
            let input = cx.new(|cx| InputState::new(window, cx).masked(true));
            input.update(cx, |state, cx| state.focus(window, cx));
            pairing.input = Some(input);
        }
        // Opening a page removes the control that had focus. The menu takes
        // focus back, so Tab and Escape still reach it. Only reclaim on a
        // page transition, or when nothing holds focus at all: reclaiming
        // on every render would steal focus from a child input (for
        // example in settings/wallpapers) that the user is typing in.
        let reclaim = (self.reclaim_focus || window.focused(cx).is_none())
            && !self.focus.contains_focused(window, cx);
        if reclaim {
            self.focus.focus(window, cx);
        }
        self.reclaim_focus = false;
        let shell = self.shell.read(cx);
        let tokens = shell.surface_tokens(NAMESPACE, None, window);
        let time = shell.time();
        let unread = shell.notification_unread_count();
        let showing_tray = shell.tray_menu.is_some();
        self.motion.finish_popup(&self.shell, window, &tokens, cx);
        let (_, ink, secondary) = materials::frost_palette(&tokens);
        let showing_notifications = self.showing_notifications;
        let showing_sensors = self.showing_sensors;
        let showing_calendar = self.calendar.is_some();
        let showing_capture = self.capture_page.is_some();
        let showing_quick_controls = self.quick_controls.is_some();
        let showing_settings = self.settings.is_some();
        let showing_information = self.information.is_some();
        let showing_subpage = showing_notifications
            || showing_calendar
            || showing_capture
            || showing_sensors
            || showing_quick_controls
            || showing_settings
            || showing_information
            || self.clipboard.is_some();
        let shell = self.shell.read(cx);
        let show_volume = Control::Volume.enabled(shell);
        let outputs: Vec<_> = if Control::Brightness.enabled(shell) {
            shell
                .output_router
                .outputs()
                .map(|output| output.name().to_owned())
                .collect()
        } else {
            Vec::new()
        };
        let sensor_panel = showing_sensors
            .then(|| Self::sensor_readings(&self.scrolls.sensors, shell.sensors.read(cx), &tokens));
        let showing_clipboard = self.clipboard.is_some();
        let content = div()
            .id("system-menu-dialog")
            .role(Role::Dialog)
            .aria_label("System menu")
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key.eq_ignore_ascii_case("escape") {
                    view.close(cx);
                } else if key.eq_ignore_ascii_case("tab") {
                    // Tab reaches every control of the menu and its pages.
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                } else if view.calendar.is_some() {
                    let months = match key.to_ascii_lowercase().as_str() {
                        "pageup" => -1,
                        "pagedown" => 1,
                        "home" => 0,
                        _ => return,
                    };
                    view.move_calendar_month(months, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .when(showing_subpage, |header| {
                        let (symbol, title) = if showing_notifications {
                            (IconName::Bell, "Notifications")
                        } else if showing_calendar {
                            (IconName::Calendar, "Calendar")
                        } else if showing_capture {
                            (IconName::Camera, "Screen Capture")
                        } else if showing_quick_controls {
                            (self.device_page.icon(), self.device_page.title())
                        } else if showing_clipboard {
                            (IconName::Clipboard, "Clipboard history")
                        } else if showing_settings {
                            (IconName::Settings, "Settings")
                        } else if showing_information {
                            (IconName::Info, "Information")
                        } else {
                            (IconName::Activity, "System sensors")
                        };
                        header.child(icon(symbol, ink).flex_shrink_0()).child(
                            div()
                                .id("system-menu-heading")
                                .role(Role::Heading)
                                .aria_level(1)
                                .flex_1()
                                .text_size(px(17.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title),
                        )
                    })
                    .when(!showing_subpage, |header| {
                        let date = shell
                            .date(crate::services::shell_config::DateDisplay::Long)
                            .unwrap_or_else(|| "Calendar".to_owned());
                        header.child(emerge::trigger(
                            "show-calendar",
                            cx,
                            |view, bounds, _, cx| {
                                view.page_motion = emerge::Emerge::new(Some(
                                    view.motion.local_origin(bounds.center()),
                                ));
                                view.open_calendar(cx);
                            },
                            |click| {
                                let label = format!("Open calendar, {time}, {date}");
                                let content = div()
                                    .flex_col()
                                    .items_start()
                                    .w_full()
                                    .child(
                                        div()
                                            .id("system-menu-heading")
                                            .role(Role::Heading)
                                            .aria_level(1)
                                            .text_size(px(23.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(ink)
                                            .child(time),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(13.))
                                            .text_color(secondary)
                                            .child(date),
                                    );
                                button::styled(
                                    "show-calendar",
                                    label,
                                    content,
                                    button::Style::rounded(),
                                    None,
                                    true,
                                    &tokens,
                                    move |event, window, cx| click(event, window, cx),
                                )
                            },
                        ))
                    })
                    .child(emerge::trigger(
                        "toggle-system-notifications",
                        cx,
                        move |view, bounds, window, cx| {
                            let origin = view.motion.local_origin(bounds.center());
                            if showing_subpage {
                                view.back_to_controls(window, cx);
                            } else {
                                view.open_notifications(cx);
                            }
                            view.page_motion = emerge::Emerge::new(Some(origin));
                            cx.notify();
                        },
                        |click| {
                            let label = if showing_subpage {
                                "Back to system controls".to_owned()
                            } else {
                                format!("Notifications, {unread} unread")
                            };
                            // Reserve a two-digit count slot whenever the
                            // button is not a back button, so the header
                            // does not shift when the count appears or
                            // disappears. When there is no unread count,
                            // use an empty spacer instead of invisible
                            // text, and the button itself keeps the shared
                            // capsule shape with the target min_w/min_h.
                            let count = (!showing_subpage).then(|| {
                                if unread == 0 {
                                    div().min_w(px(28.)).flex_shrink_0()
                                } else {
                                    div()
                                        .min_w(px(28.))
                                        .flex_shrink_0()
                                        .text_center()
                                        .child(unread.to_string())
                                }
                            });
                            let content = div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(icon(
                                    if showing_subpage {
                                        IconName::ArrowLeft
                                    } else {
                                        IconName::Bell
                                    },
                                    ink,
                                ))
                                .children(count);
                            button::button(
                                "toggle-system-notifications",
                                label,
                                content,
                                None,
                                true,
                                &tokens,
                                move |event, window, cx| click(event, window, cx),
                            )
                        },
                    ))
                    .when(!showing_subpage, |header| {
                        header.child(emerge::trigger(
                            "settings",
                            cx,
                            |view, bounds, window, cx| {
                                view.open_settings(window, cx);
                                view.page_motion = emerge::Emerge::new(Some(
                                    view.motion.local_origin(bounds.center()),
                                ));
                                cx.notify();
                            },
                            |click| {
                                let tip_tokens = tokens.clone();
                                div()
                                    .id("tip-settings")
                                    .tooltip(move |_, cx| {
                                        tooltip::inline("Settings".into(), &tip_tokens, cx)
                                    })
                                    .child(button::icon_button(
                                        "settings",
                                        "Settings",
                                        icon(IconName::Settings, ink).flex_shrink_0(),
                                        None,
                                        true,
                                        &tokens,
                                        move |event, window, cx| click(event, window, cx),
                                    ))
                                    .into_any_element()
                            },
                        ))
                    })
                    .child(button::icon_button_with_focus(
                        "close-system-menu",
                        "Close system menu",
                        icon(IconName::X, ink).flex_shrink_0(),
                        None,
                        true,
                        &tokens,
                        &self.close_focus,
                        cx.listener(|view, _, _, cx| view.close(cx)),
                    )),
            )
            .when_some(self.settings.clone(), |menu, settings| {
                // Settings ends its pages in a droplet, whose two rings reach
                // further than a row's one. The clip keeps their room.
                let page = div().flex_1().min_h(px(0.)).overflow_hidden();
                menu.child(
                    controls::ring_room(page, controls::FocusShape::Rectangle, &tokens)
                        .child(settings),
                )
            })
            .when_some(self.information.clone(), |menu, information| {
                menu.child(
                    div()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_hidden()
                        .child(information),
                )
            })
            .when_some(self.clipboard.clone(), |menu, clipboard| {
                // The page's entries and its button reach its edges, so the
                // clip keeps a focus ring's room around the page.
                let page = div().flex_1().min_h(px(0.)).overflow_hidden();
                menu.child(
                    controls::ring_room(page, controls::FocusShape::Rectangle, &tokens)
                        .child(clipboard),
                )
            })
            .when(showing_quick_controls, |menu| {
                menu.child(self.quick_controls(window, &tokens, cx))
            })
            .children(sensor_panel)
            .when_some(self.calendar.as_ref(), |menu, calendar| {
                menu.child(self.calendar_page(calendar, &tokens, cx))
            })
            .when_some(self.capture_page.as_ref(), |menu, capture| {
                menu.child(self.capture_tools(capture, &tokens, cx))
            })
            .when(showing_notifications, |menu| {
                menu.child(self.notifications(&tokens, cx))
            })
            .when(!showing_subpage && showing_tray, |menu| {
                menu.child(self.tray_menu(&tokens, cx))
            })
            .when(!showing_subpage && !showing_tray, |menu| {
                let controls_page = div()
                    .id("system-controls-home")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3();
                let controls_page =
                    controls::ring_room(controls_page, controls::FocusShape::Rectangle, &tokens);
                let controls_page =
                    controls::reveal_focus(controls_page, &self.scrolls.home, &tokens)
                        .children(show_volume.then(|| self.row(Control::Volume, None, &tokens, cx)))
                        .children(
                            outputs
                                .iter()
                                .map(|output| {
                                    self.row(Control::Brightness, Some(output), &tokens, cx)
                                })
                                .collect::<Vec<_>>(),
                        )
                        .child(self.shortcuts_and_tray(&tokens, cx));
                menu.child(controls_page).child(
                    self.session_actions(&tokens, cx)
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(materials::bar_edge(&tokens))
                        .pt_2(),
                )
            });
        let page_size = self.motion.content_size(window.viewport_size());
        let content = self.page_motion.page(window, &tokens, page_size, content);
        let backdrop = self.shell.read(cx).refraction_backdrop(NAMESPACE, &tokens);
        self.motion.panel(
            window,
            &tokens,
            &self.shell,
            emerge::frost_surface(&tokens, cx).child(content),
            backdrop,
            cx,
        )
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use gpui::point;

    #[test]
    fn test_ui_system_menu_volume_icon_distinguishes_zero_muted_and_unavailable() -> Result<()> {
        // -- Exec & Check
        // Unmuted 0% is the bare speaker; muted is crossed at any
        // level, including 0%; unavailable outranks both.
        assert_eq!(volume_icon(Some(0), false), IconName::Volume);
        assert_eq!(volume_icon(Some(0), true), IconName::VolumeX);
        assert_eq!(volume_icon(Some(65), true), IconName::VolumeX);
        assert_eq!(volume_icon(None, false), IconName::VolumeOff);
        assert_eq!(volume_icon(None, true), IconName::VolumeOff);
        assert_eq!(volume_icon(Some(30), false), IconName::Volume1);
        assert_eq!(volume_icon(Some(80), false), IconName::Volume2);

        Ok(())
    }

    #[test]
    fn test_ui_system_menu_pairing_drop_cancels_and_rejects_prompt() -> Result<()> {
        // -- Setup & Fixtures
        let (sender, prompts) = async_channel::bounded(1);
        let receiver = prompts.clone();
        let (answer, response) = async_channel::bounded(1);
        let pairing = Pairing {
            prompts,
            name: "Headphones".into(),
            prompt: Some(Prompt {
                message: "Confirm pairing".into(),
                input: None,
                answer: Some(answer),
            }),
            input: None,
            invalid: false,
        };

        // -- Exec
        drop(pairing);

        // -- Check
        assert!(sender.is_closed());
        assert!(receiver.is_closed());
        assert!(matches!(
            response.try_recv(),
            Err(async_channel::TryRecvError::Closed)
        ));
        Ok(())
    }

    #[test]
    fn test_ui_system_menu_close_icon_button_builds_with_focus_handle() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let app = gpui::TestApp::new();
        let focus_handle = app.read(|app| app.focus_handle());

        // -- Exec & Check
        let _ = button::icon_button_with_focus(
            "close-system-menu",
            "Close system menu",
            icon(IconName::X, materials::to_rgba(tokens.colors.ink)),
            None,
            true,
            &tokens,
            &focus_handle,
            |_, _, _| {},
        );

        Ok(())
    }

    #[test]
    fn test_ui_system_menu_sensor_indicators_omit_missing_readings() -> Result<()> {
        // -- Setup & Fixtures
        let sample = crate::services::sensors::Sample {
            cpu: Some(5),
            cpu_temperature: Some(65.),
            memory: Some((1, 4)),
            ..Default::default()
        };

        // -- Exec & Check
        assert_eq!(
            sensor_indicators(&sample).collect::<Vec<_>>(),
            ["CPU 5% · 65°", "RAM 25%"]
        );
        assert_eq!(sensor_indicators(&Default::default()).count(), 0);

        Ok(())
    }

    #[test]
    fn test_ui_system_menu_push_uses_vertical_direction_and_accumulates_trackpad_pixels()
    -> Result<()> {
        // -- Setup & Fixtures
        let mut scroll = ScrollSteps::default();
        let now = std::time::Instant::now();

        // -- Exec & Check
        assert_eq!(scroll.push(ScrollDelta::Lines(point(3., 0.)), now), 0);
        assert_eq!(scroll.push(ScrollDelta::Lines(point(0., -3.)), now), -1);
        assert_eq!(
            scroll.push(ScrollDelta::Pixels(point(px(0.), px(14.))), now),
            0
        );
        assert_eq!(
            scroll.push(ScrollDelta::Pixels(point(px(0.), px(14.))), now),
            1
        );
        assert_eq!(
            scroll.push(ScrollDelta::Pixels(point(px(0.), px(-24.))), now),
            -1
        );
        assert_eq!(
            scroll.push(
                ScrollDelta::Pixels(point(px(0.), px(23.))),
                now + Duration::from_secs(1)
            ),
            0
        );

        Ok(())
    }
}

// endregion: --- Tests
