//! Settings pages and form state.

use crate::theme::icons::IconName;
use gpui::{Context, Entity, Focusable, IntoElement, Render, Role, Window, div, prelude::*, px};
use log::{error, warn};

use super::color_section;
use super::default_apps_page::DefaultAppsPage;
use crate::services::file_chooser::{self, Choice};
use crate::services::night_light;
use crate::services::rcomp_color::{ColorTelemetry, MonitorColorConfig};
use crate::services::shell_config::{
    AppearanceSettings, Knob, MAX_DOCK_ITEMS, MAX_MIN_CORNER_RADIUS,
};
use crate::services::wallpaper::WallpaperMode;
use crate::theme::{Tokens, button, controls, level, materials, row::Row, slider, toggle};
use crate::ui::osd::Mishap;
use crate::ui::shell::ShellApp;

/// Settings panel surface.
///
/// Settings pages displayed inside the system menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Wallpaper,
    Appearance,
    Shell,
    Displays,
    DefaultApps,
}

/// A tuning setting on the Appearance page.
#[derive(Clone, Copy)]
enum Tuning {
    GlassOpacity,
    FrostOpacity,
    MinCornerRadius,
}

pub(in crate::ui) struct SettingsPanel {
    shell: Entity<ShellApp>,
    page: SettingsPage,
    showing_pages: bool,

    /// The page link and its source row share one keyboard stop. Only one
    /// is in the tree at once, so returning restores focus to the source.
    navigation_focus: gpui::FocusHandle,

    static_path_state: Entity<crate::theme::text_input::InputState>,
    slideshow_folder_state: Entity<crate::theme::text_input::InputState>,
    interval_state: Entity<crate::theme::text_input::InputState>,
    accent_state: Entity<crate::theme::text_input::InputState>,
    bar_output_state: Entity<crate::theme::text_input::InputState>,

    /// The pending wallpaper fit.
    wallpaper_fit: crate::services::wallpaper::WallpaperFit,
    wallpaper_mode: WallpaperMode,

    /// The pending slideshow shuffle setting.
    wallpaper_shuffle: bool,

    /// The pending appearance settings.
    pub(in crate::ui) appearance: crate::services::shell_config::AppearanceSettings,

    /// The pending shell settings.
    shell_settings: crate::services::shell_config::ShellSettings,
    pub(in crate::ui) status: Option<String>,
    pub(in crate::ui) pending: bool,
    night_light_actions: Option<std::sync::mpsc::SyncSender<bool>>,
    night_light_status: Option<Result<night_light::State, crate::Failure>>,
    night_light_pending: Option<bool>,

    /// What went wrong with Night Light, as the row words it. The raw error
    /// is in Diagnostics and the log.
    night_light_mishap: Option<Mishap>,
    pending_browse_path: Option<String>,

    /// The folder chooser's queue. `None` until Browse first asks for a
    /// folder, and after the worker stops.
    folder_chooser: Option<std::sync::mpsc::SyncSender<file_chooser::Request>>,

    /// The panel's hold on the open chooser. Browse opens no second one
    /// over it, and dropping the hold closes it, so a chooser never outlives
    /// the panel.
    choosing_folder: Option<async_channel::Sender<()>>,
    pending_bar_output: Option<String>,

    /// The Default Apps page, which owns its own state and worker.
    pub(in crate::ui) default_apps: Entity<DefaultAppsPage>,

    /// Per-monitor rcomp color state, present only when running under rcomp.
    color_config: Option<MonitorColorConfig>,
    color_telemetry: Option<ColorTelemetry>,
    color_warnings: Vec<String>,

    /// Where the page is scrolled to. The page brings the control that
    /// takes the keyboard into view.
    pub(in crate::ui) scroll: controls::PageScroll,
}

impl SettingsPanel {
    pub fn new(
        shell: Entity<ShellApp>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
        settings: crate::services::wallpaper::WallpaperSettings,
        config: crate::services::shell_config::ShellConfig,
    ) -> Self {
        let static_path_state = cx.new(|cx| {
            crate::theme::text_input::InputState::new(window, cx)
                .default_value(settings.static_path.unwrap_or_default())
        });
        let slideshow_folder_state = cx.new(|cx| {
            crate::theme::text_input::InputState::new(window, cx)
                .default_value(settings.slideshow_folder.unwrap_or_default())
        });
        let interval_state = cx.new(|cx| {
            crate::theme::text_input::InputState::new(window, cx)
                .default_value(settings.interval_seconds.to_string())
        });
        let accent_state = cx.new(|cx| {
            crate::theme::text_input::InputState::new(window, cx).default_value(
                config
                    .appearance
                    .accent
                    .map(|color| color.to_string())
                    .unwrap_or_default(),
            )
        });
        let bar_output_state = cx.new(|cx| {
            crate::theme::text_input::InputState::new(window, cx)
                .default_value(config.shell.bar_output.clone().unwrap_or_default())
        });
        let mut night_light_mishap = None;
        let (night_light_actions, night_light_status) = if shell.read(cx).offline_mode {
            (None, Some(Ok(night_light::State::Unavailable)))
        } else {
            match night_light::watch() {
                Ok((actions, updates)) => {
                    cx.spawn(async move |view, cx| {
                        while let Ok(update) = updates.recv().await {
                            if view
                                .update(cx, |panel, cx| panel.apply_night_light(update, cx))
                                .is_err()
                            {
                                return;
                            }
                        }
                        let _ = view.update(cx, |panel, cx| {
                            panel.night_light_actions = None;
                            panel.night_light_pending = None;
                            let stopped = crate::Error::custom("Night Light worker stopped");
                            panel.read_night_light(Err(stopped.into()), cx);
                            cx.notify();
                        });
                    })
                    .detach();
                    (Some(actions), None)
                }
                Err(error) => {
                    let failure = crate::Failure::from(error);
                    night_light_mishap = Some(report_night_light(
                        &shell,
                        Mishap::NightLightUnavailable,
                        &failure,
                        cx,
                    ));
                    (None, Some(Err(failure)))
                }
            }
        };
        let default_apps = cx.new(|_| DefaultAppsPage::new(shell.clone()));
        Self {
            shell,
            static_path_state,
            slideshow_folder_state,
            interval_state,
            accent_state,
            bar_output_state,
            wallpaper_fit: settings.fit,
            wallpaper_mode: settings.mode,
            wallpaper_shuffle: settings.shuffle,
            appearance: config.appearance,
            shell_settings: config.shell,
            status: None,
            pending: false,
            night_light_actions,
            night_light_status,
            night_light_pending: None,
            night_light_mishap,
            pending_browse_path: None,
            folder_chooser: None,
            choosing_folder: None,
            pending_bar_output: None,
            default_apps,
            color_config: None,
            color_telemetry: None,
            color_warnings: Vec::new(),
            scroll: controls::PageScroll::default(),
            page: SettingsPage::Wallpaper,
            showing_pages: true,
            navigation_focus: cx.focus_handle().tab_index(0).tab_stop(true),
        }
    }

    fn show_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.page = page;
        self.showing_pages = false;
        self.scroll.cancel();
        self.scroll.set_offset(Default::default());
        self.status = None;
        cx.notify();
    }

    /// Show the Default Apps page and read the defaults in effect.
    pub(in crate::ui) fn open_default_apps(&mut self, cx: &mut Context<Self>) {
        self.show_page(SettingsPage::DefaultApps, cx);
        self.default_apps.update(cx, |page, cx| page.open(cx));
    }

    pub(in crate::ui) fn open_displays(&mut self, cx: &mut Context<Self>) {
        self.show_page(SettingsPage::Displays, cx);
    }

    /// Open the appearance controls used for accessibility.
    pub(in crate::ui) fn open_appearance(&mut self, cx: &mut Context<Self>) {
        self.show_page(SettingsPage::Appearance, cx);
    }

    /// Keep the menu's narrow column for the form or its list of pages.
    fn page_list(&self, tokens: &Tokens, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut list = div()
            .id("settings-pages")
            .role(Role::List)
            .aria_label("Settings pages")
            .flex()
            .flex_col()
            .gap_2();
        for (page, id, name, symbol, hint) in [
            (
                SettingsPage::Wallpaper,
                "page-wallpaper",
                "Wallpaper",
                IconName::Image,
                "Static or slideshow",
            ),
            (
                SettingsPage::Appearance,
                "page-appearance",
                "Appearance",
                IconName::Palette,
                "Colour and motion",
            ),
            (
                SettingsPage::Displays,
                "page-displays",
                "Displays",
                IconName::Monitor,
                "Bar and Night Light",
            ),
            (
                SettingsPage::Shell,
                "page-shell",
                "Shell",
                IconName::LayoutDashboard,
                "Clock, bar and dock",
            ),
            (
                SettingsPage::DefaultApps,
                "page-default-apps",
                "Default Apps",
                IconName::AppWindow,
                "Files and links",
            ),
        ] {
            let mut entry = Row::new(id, name)
                .role(Role::Button)
                .aria_label(name)
                .leading_icon(symbol)
                .trailing_hint(hint)
                .on_click(cx.listener(move |panel, _, window, cx| {
                    panel.navigation_focus.focus(window, cx);
                    if page == SettingsPage::DefaultApps {
                        panel.open_default_apps(cx);
                    } else {
                        panel.show_page(page, cx);
                    }
                }));
            if self.page == page {
                entry = entry.focus_handle(&self.navigation_focus);
            }
            list = list.child(
                div()
                    .id(format!("{id}-row"))
                    .role(Role::ListItem)
                    .child(entry.build(tokens)),
            );
        }
        list
    }

    /// Take in what the Night Light worker reports.
    pub(in crate::ui) fn apply_night_light(
        &mut self,
        update: night_light::Update,
        cx: &mut Context<Self>,
    ) {
        match update {
            night_light::Update::Status(status) => self.read_night_light(status, cx),
            night_light::Update::Completed { status, error } => {
                let on = self.night_light_pending.take().unwrap_or(true);
                self.read_night_light(status, cx);
                if let Some(error) = error {
                    self.night_light_mishap = Some(report_night_light(
                        &self.shell,
                        Mishap::NightLight { on },
                        &error,
                        cx,
                    ));
                }
            }
        }
        cx.notify();
    }

    /// Keep a reading of Night Light's state. A reading that failed shows as
    /// its sentence, and one that worked clears the last failure.
    fn read_night_light(
        &mut self,
        status: Result<night_light::State, crate::Failure>,
        cx: &mut Context<Self>,
    ) {
        self.night_light_mishap = status
            .as_ref()
            .err()
            .map(|error| report_night_light(&self.shell, Mishap::NightLightUnavailable, error, cx));
        self.night_light_status = Some(status);
    }

    /// The sentence under the Night Light row: what went wrong, or what the
    /// session lacks when Night Light cannot run in it. The raw error never
    /// shows here.
    pub(in crate::ui) fn night_light_note(&self) -> Option<String> {
        let missing = self.night_light_actions.is_some()
            && self.night_light_status == Some(Ok(night_light::State::Unavailable));
        self.night_light_mishap
            .clone()
            .or_else(|| missing.then_some(Mishap::NightLightUnavailable))
            .map(|mishap| mishap.sentence())
    }

    fn night_light_row(
        &self,
        tokens: &crate::theme::Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use night_light::State;
        let state = self
            .night_light_status
            .as_ref()
            .and_then(|status| status.as_ref().ok())
            .copied();
        let value = match (self.night_light_pending, state) {
            (Some(true), _) => "Starting…",
            (Some(false), _) => "Stopping…",
            (None, Some(State::Active)) => "On",
            (None, Some(State::Inactive)) => "Off",
            (None, Some(State::Changing)) => "Changing…",
            (None, Some(State::Failed)) => "Failed",
            (None, Some(State::Unavailable)) => "Unavailable",
            (None, None) if self.night_light_status.is_none() => "Checking…",
            (None, None) => "Unavailable",
        };
        let target = state
            .and_then(State::toggle_target)
            .filter(|_| self.night_light_pending.is_none() && self.night_light_actions.is_some());
        let note = self.night_light_note();
        let (_, _, secondary) = materials::frost_palette(tokens);
        let on = state == Some(State::Active);
        // The track shows on and off. Any other status stays in words.
        let status = (!matches!(value, "On" | "Off")).then_some(value);
        let faded = f32::from(tokens.meniscus().droplet.disabled.percent()) / 100.;
        let label = status.map_or_else(
            || "Night Light".to_owned(),
            |status| format!("Night Light · {status}"),
        );
        let row = toggle::row("settings-night-light", label, on, tokens)
            .aria_label(format!("Night Light, {value}"))
            .when(target.is_none(), |control| control.opacity(faded))
            .when_some(target, |control, enabled| {
                control.on_click(cx.listener(move |panel, _, _, cx| {
                    if panel.night_light_pending.is_some() {
                        return;
                    }
                    if let Some(actions) = &panel.night_light_actions {
                        match actions.try_send(enabled) {
                            Ok(()) => {
                                panel.night_light_pending = Some(enabled);
                                panel.night_light_mishap = None;
                            }
                            Err(error) => {
                                let error = crate::Error::custom_from_err(error).into();
                                panel.night_light_mishap = Some(report_night_light(
                                    &panel.shell,
                                    Mishap::NightLight { on: enabled },
                                    &error,
                                    cx,
                                ));
                            }
                        }
                        cx.notify();
                    }
                }))
            });
        let control = if target.is_some() {
            controls::projective_press(row, tokens).into_any_element()
        } else {
            controls::block_panel_press(row).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(control)
            .child(div().text_size(px(12.)).text_color(secondary)
                .child("Enable scheduled color adjustment for this session. Daytime can use a neutral temperature."))
            .children(note.map(|note| {
                div()
                    .debug_selector(|| "settings-night-light-note".to_owned())
                    .text_size(px(12.))
                    .text_color(secondary)
                    .child(note)
            }))
    }

    /// The pending configuration that the panel would apply.
    fn pending_config(&self) -> crate::services::shell_config::ShellConfig {
        crate::services::shell_config::ShellConfig {
            appearance: self.appearance,
            shell: self.shell_settings.clone(),
        }
    }

    /// Apply the pending configuration to the shell.
    pub(in crate::ui) fn apply_pending_config(&mut self, cx: &mut Context<Self>) {
        let config = self.pending_config();
        let shell = self.shell.clone();
        match shell.update(cx, |app, _| app.apply_shell_config(config)) {
            Ok(_) => {
                self.pending = true;
                self.status = Some("Applying...".to_owned());
            }
            Err(error) => {
                self.status = Some(format!("Error: {error}"));
            }
        }
        cx.notify();
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(path) = self.pending_browse_path.take() {
            self.slideshow_folder_state.update(cx, |state, cx| {
                state.set_value(path, window, cx);
            });
        }
        if let Some(output) = self.pending_bar_output.take() {
            self.bar_output_state.update(cx, |state, cx| {
                state.set_value(output, window, cx);
            });
        }
        let tokens =
            self.shell
                .read(cx)
                .surface_tokens(crate::ui::system_menu::NAMESPACE, None, window);
        let (_, _, secondary) = materials::frost_palette(&tokens);
        // The body clips what it scrolls, so the panel keeps a focus ring's
        // room around its controls. A page ends in a droplet, whose two
        // rings reach further, so the body's clip keeps that much, and the
        // menu's clip around the page does too.
        let ring = px(controls::focus_room(
            controls::FocusShape::Rectangle,
            &tokens,
        ));
        let rings = px(controls::focus_room(
            controls::FocusShape::Rectangle,
            &tokens,
        ));

        let body = if self.showing_pages {
            self.page_list(&tokens, cx).into_any_element()
        } else {
            match self.page {
                SettingsPage::Wallpaper => {
                    self.wallpaper_page(&tokens, window, cx).into_any_element()
                }
                SettingsPage::Appearance => {
                    self.appearance_page(&tokens, window, cx).into_any_element()
                }
                SettingsPage::Shell => self.shell_page(&tokens, cx).into_any_element(),
                SettingsPage::Displays => {
                    self.displays_page(&tokens, window, cx).into_any_element()
                }
                SettingsPage::DefaultApps => self.default_apps.clone().into_any_element(),
            }
        };

        div()
            .size_full()
            .px(ring)
            .pt(ring)
            .flex()
            .flex_col()
            .gap_3()
            .when(!self.showing_pages, |panel| {
                panel.child(
                    div().self_start().child(
                        Row::new("settings-pages-link", "Settings pages")
                            .full_width(false)
                            .role(Role::Button)
                            .aria_label("Back to Settings pages")
                            .leading_icon(IconName::Grid2x2)
                            .focus_handle(&self.navigation_focus)
                            .on_click(cx.listener(|panel, _, window, cx| {
                                panel.navigation_focus.focus(window, cx);
                                panel.showing_pages = true;
                                panel.scroll.cancel();
                                panel.scroll.set_offset(Default::default());
                                panel.status = None;
                                cx.notify();
                            }))
                            .build(&tokens),
                    ),
                )
            })
            .child(
                controls::reveal_focus(
                    div()
                        .id("settings-body")
                        .flex_1()
                        .min_h(px(0.0))
                        .mx(-rings)
                        .mt(-rings)
                        .p(rings)
                        .overflow_y_scroll(),
                    &self.scroll,
                    &tokens,
                )
                .child(body),
            )
            .child(
                div()
                    .text_color(secondary)
                    .text_size(px(12.0))
                    .child(if self.pending {
                        "Applying...".to_owned()
                    } else {
                        self.status.clone().unwrap_or_else(|| "Ready".to_owned())
                    }),
            )
    }
}

/// A text input in its paper field, which draws the input's keyboard focus:
/// an accent border and the input's ring.
fn text_field(
    state: &Entity<crate::theme::text_input::InputState>,
    tokens: &Tokens,
    window: &Window,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let id = gpui::ElementId::View(state.entity_id());
    controls::field(id, focused, tokens).w_full().child(
        crate::theme::text_input::Input::new(state)
            .appearance(false)
            .w_full(),
    )
}

/// Send the raw error of a Night Light failure to the log and to
/// Diagnostics, and hand back the mishap whose sentence the row shows.
fn report_night_light(
    shell: &Entity<ShellApp>,
    mishap: Mishap,
    detail: &crate::Failure,
    cx: &mut gpui::App,
) -> Mishap {
    let action = mishap.action();
    warn!("{action} failed: {detail}");
    shell.update(cx, |shell, _| {
        shell.failure_history.record(action, detail.clone());
    });
    mishap
}

// region:    --- Browse

impl SettingsPanel {
    /// Ask the desktop portal for the slideshow folder, on the chooser's
    /// worker. GPUI's own prompt would make the panel the chooser's parent,
    /// which no layer surface can be.
    fn browse_slideshow_folder(&mut self, cx: &mut Context<Self>) {
        if self.choosing_folder.is_some() {
            return;
        }
        if self.folder_chooser.is_none() {
            if self.shell.read(cx).offline_mode {
                let offline = crate::Error::custom("The folder chooser is unavailable offline");
                return self.fail_browse(offline, cx);
            }
            match file_chooser::watch() {
                Ok(worker) => self.connect_folder_chooser(worker, cx),
                Err(error) => {
                    error!("could not start the folder chooser worker: {error}");
                    return self.fail_browse(crate::Error::from(error), cx);
                }
            }
        }
        let (keep, wanted) = async_channel::bounded(1);
        let request = file_chooser::Request {
            title: "Select slideshow folder".to_owned(),
            wanted,
        };
        let sent = self
            .folder_chooser
            .as_ref()
            .is_some_and(|chooser| chooser.try_send(request).is_ok());
        if sent {
            self.set_choosing_folder(Some(keep), cx);
        } else {
            self.folder_chooser = None;
            self.fail_browse(crate::Error::custom("The folder chooser stopped"), cx);
        }
    }

    /// Use `worker` for every folder request, and apply its answers as they
    /// arrive.
    pub(in crate::ui) fn connect_folder_chooser(
        &mut self,
        (requests, answers): (
            std::sync::mpsc::SyncSender<file_chooser::Request>,
            async_channel::Receiver<file_chooser::Answer>,
        ),
        cx: &mut Context<Self>,
    ) {
        self.folder_chooser = Some(requests);
        cx.spawn(async move |panel, cx| {
            while let Ok(answer) = answers.recv().await {
                let applied = panel.update(cx, |panel, cx| panel.apply_folder_choice(answer, cx));
                if applied.is_err() {
                    return;
                }
            }
            let _ = panel.update(cx, |panel, cx| {
                panel.folder_chooser = None;
                panel.set_choosing_folder(None, cx);
            });
        })
        .detach();
        // A panel that goes away while its chooser is open, as it does when
        // the person leaves the Settings page, lets the menu's click target
        // take presses again.
        cx.on_release(|panel, cx| {
            if panel.choosing_folder.is_some() {
                panel
                    .shell
                    .update(cx, |shell, _| shell.set_chooser_open(false));
            }
        })
        .detach();
    }

    /// Keep `hold` on the chooser that opened, or none once it is gone, and
    /// tell the shell, which takes clicks outside the menu only while no
    /// chooser is open.
    fn set_choosing_folder(
        &mut self,
        hold: Option<async_channel::Sender<()>>,
        cx: &mut Context<Self>,
    ) {
        let open = hold.is_some();
        self.choosing_folder = hold;
        self.shell
            .update(cx, |shell, _| shell.set_chooser_open(open));
    }

    /// Fill the slideshow folder field with the chosen folder. A cancelled
    /// chooser changes nothing.
    fn apply_folder_choice(&mut self, answer: file_chooser::Answer, cx: &mut Context<Self>) {
        self.set_choosing_folder(None, cx);
        match answer {
            Ok(Choice::Folder(path)) => {
                self.pending_browse_path = Some(path.to_string_lossy().into_owned());
                cx.notify();
            }
            Ok(Choice::Cancelled) => {}
            Err(failure) => self.fail_browse(failure, cx),
        }
    }

    /// The text in the slideshow folder field.
    #[cfg(test)]
    pub(in crate::ui) fn slideshow_folder(&self, cx: &gpui::App) -> String {
        self.slideshow_folder_state.read(cx).value().to_string()
    }

    /// Tell the person to type the path, and pass the raw error on to
    /// Diagnostics and the log.
    fn fail_browse(&mut self, detail: impl Into<crate::Failure>, cx: &mut Context<Self>) {
        let detail = detail.into();
        self.shell.update(cx, |shell, cx| {
            shell
                .osd
                .fail(Mishap::ChooseFolder, detail, &mut shell.failure_history);
            cx.notify();
        });
    }
}

// endregion: --- Browse

impl SettingsPanel {
    /// The Wallpaper page. It owns the wallpaper path, folder, and interval.
    fn wallpaper_page(
        &mut self,
        tokens: &crate::theme::Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, ink, secondary) = materials::frost_palette(tokens);

        let on_browse = cx.listener(|panel, _, _, cx| panel.browse_slideshow_folder(cx));

        let apply = cx.listener(|panel, _, _, cx| {
            if panel.pending {
                return;
            }
            let fit = panel.wallpaper_fit;
            let result = match panel.wallpaper_mode {
                WallpaperMode::Static => {
                    let path = panel.static_path_state.read(cx).value().to_string();
                    panel
                        .shell
                        .update(cx, |app, _| app.apply_wallpaper_static_user_with(path, fit));
                    Ok(())
                }
                WallpaperMode::Slideshow => {
                    let folder = panel.slideshow_folder_state.read(cx).value().to_string();
                    let interval = panel.interval_state.read(cx).value().parse().unwrap_or(0);
                    panel
                        .shell
                        .update(cx, |app, _| {
                            app.apply_wallpaper_slideshow_user_with(
                                folder,
                                interval,
                                fit,
                                panel.wallpaper_shuffle,
                            )
                        })
                        .map(|_| ())
                }
            };
            panel.status = Some(match result {
                Ok(()) => {
                    panel.pending = true;
                    "Applying...".to_owned()
                }
                Err(error) => format!("Error: {error}"),
            });
            cx.notify();
        });

        let on_fit_fill = cx.listener(|panel, _, _, cx| {
            panel.wallpaper_fit = crate::services::wallpaper::WallpaperFit::Fill;
            cx.notify();
        });
        let on_fit_fit = cx.listener(|panel, _, _, cx| {
            panel.wallpaper_fit = crate::services::wallpaper::WallpaperFit::Fit;
            cx.notify();
        });
        let on_fit_cover = cx.listener(|panel, _, _, cx| {
            panel.wallpaper_fit = crate::services::wallpaper::WallpaperFit::Cover;
            cx.notify();
        });
        let on_fit_center = cx.listener(|panel, _, _, cx| {
            panel.wallpaper_fit = crate::services::wallpaper::WallpaperFit::Center;
            cx.notify();
        });

        let shuffle = self.wallpaper_shuffle;
        let on_toggle_shuffle = cx.listener(move |panel, _, _, cx| {
            panel.wallpaper_shuffle = !shuffle;
            cx.notify();
        });

        let (slideshow_active, slideshow_paused) = {
            let shell = self.shell.read(cx);
            (
                shell.wallpaper_slideshow_active(),
                shell.wallpaper_slideshow_paused(),
            )
        };
        let on_toggle_pause = {
            let shell = self.shell.clone();
            cx.listener(move |panel, _, _, cx| {
                let paused = shell.update(cx, |app, _| app.toggle_wallpaper_slideshow_pause());
                panel.status = Some(if paused {
                    "Slideshow paused".to_owned()
                } else {
                    "Slideshow resumed".to_owned()
                });
                cx.notify();
            })
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                [
                    ("wallpaper-mode-static", "Static", WallpaperMode::Static),
                    (
                        "wallpaper-mode-slideshow",
                        "Slideshow",
                        WallpaperMode::Slideshow,
                    ),
                ]
                .into_iter()
                .fold(
                    controls::segmented("wallpaper-mode", tokens),
                    |group, (id, label, mode)| {
                        group.with_choice(
                            id,
                            label,
                            self.wallpaper_mode == mode,
                            cx.listener(move |panel, _, _, cx| {
                                panel.wallpaper_mode = mode.clone();
                                cx.notify();
                            }),
                        )
                    },
                )
                .finish()
                .debug_selector(|| "wallpaper-mode".to_owned()),
            )
            .when(self.wallpaper_mode == WallpaperMode::Static, |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_color(ink)
                                .text_size(px(12.0))
                                .child("Image path"),
                        )
                        .child(text_field(&self.static_path_state, tokens, window, cx)),
                )
            })
            .when(self.wallpaper_mode == WallpaperMode::Slideshow, |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_color(ink)
                                .text_size(px(12.0))
                                .child("Slideshow folder"),
                        )
                        .child(text_field(&self.slideshow_folder_state, tokens, window, cx))
                        .child(
                            div()
                                .self_start()
                                .debug_selector(|| "browse-slideshow".to_owned())
                                .child(button::droplet(
                                    "browse-slideshow",
                                    "Browse",
                                    "Browse",
                                    button::Tone::Neutral,
                                    None,
                                    true,
                                    tokens,
                                    on_browse,
                                )),
                        )
                        .child(
                            div()
                                .text_color(ink)
                                .text_size(px(12.0))
                                .child("Interval (seconds)"),
                        )
                        .child(text_field(&self.interval_state, tokens, window, cx))
                        .child(toggle_row(
                            "Shuffle slideshow",
                            self.wallpaper_shuffle,
                            on_toggle_shuffle,
                            tokens,
                        ))
                        .child(if slideshow_active {
                            let pause_label = if slideshow_paused {
                                "Resume Slideshow"
                            } else {
                                "Pause Slideshow"
                            };
                            div()
                                .self_start()
                                .child(button::droplet(
                                    "toggle-slideshow-pause",
                                    pause_label,
                                    pause_label,
                                    button::Tone::Neutral,
                                    None,
                                    true,
                                    tokens,
                                    on_toggle_pause,
                                ))
                                .into_any_element()
                        } else {
                            div()
                                .id("slideshow-pause-unavailable")
                                .text_color(secondary)
                                .text_size(px(12.0))
                                .child("Start a slideshow to enable pause and resume.")
                                .into_any_element()
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(secondary).text_size(px(13.)).child("Fit"))
                    .child(
                        controls::segmented("wallpaper-fit", tokens)
                            .with_choice(
                                "fit-fill",
                                "Fill",
                                self.wallpaper_fit
                                    == crate::services::wallpaper::WallpaperFit::Fill,
                                on_fit_fill,
                            )
                            .with_choice(
                                "fit-fit",
                                "Fit",
                                self.wallpaper_fit == crate::services::wallpaper::WallpaperFit::Fit,
                                on_fit_fit,
                            )
                            .with_choice(
                                "fit-cover",
                                "Cover",
                                self.wallpaper_fit
                                    == crate::services::wallpaper::WallpaperFit::Cover,
                                on_fit_cover,
                            )
                            .with_choice(
                                "fit-center",
                                "Center",
                                self.wallpaper_fit
                                    == crate::services::wallpaper::WallpaperFit::Center,
                                on_fit_center,
                            )
                            .finish()
                            .debug_selector(|| "wallpaper-fit".to_owned()),
                    ),
            )
            .child(
                div()
                    .self_start()
                    .debug_selector(|| "apply-wallpaper".to_owned())
                    .child(button::droplet(
                        "apply-wallpaper",
                        "Apply Wallpaper",
                        "Apply Wallpaper",
                        button::Tone::Accent,
                        None,
                        true,
                        tokens,
                        apply,
                    )),
            )
    }

    /// The Appearance page. It owns the material preferences.
    fn accent_choices(&self, tokens: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.accent_state.read(cx).value();
        let mut group = div()
            .id("accent-choices")
            .role(Role::RadioGroup)
            .aria_label("Accent colour")
            .flex()
            .flex_col()
            .gap_1();
        let choices = std::iter::once(("Theme", None)).chain(
            crate::theme::Palette::ACCENTS
                .into_iter()
                .map(|(name, color)| (name, Some(color))),
        );
        for (name, color) in choices {
            let hex = color.map(|color| color.to_string()).unwrap_or_default();
            let selected =
                !self.appearance.wallpaper_accent && value.trim().eq_ignore_ascii_case(&hex);
            let entry = Row::new(format!("accent-{name}"), name)
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_toggled(selected)
                .selected(selected)
                .leading(div().size(px(12.)).rounded_full().bg(materials::to_rgba(
                    color.unwrap_or(tokens.meniscus().colors.accent),
                )))
                .on_click(cx.listener(move |panel, _, window, cx| {
                    panel.appearance.wallpaper_accent = false;
                    panel
                        .accent_state
                        .update(cx, |input, cx| input.set_value(hex.clone(), window, cx));
                    cx.notify();
                }))
                .build(tokens);
            group = group.child(entry);
        }
        group
    }

    fn appearance_page(
        &mut self,
        tokens: &crate::theme::Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, ink, secondary) = materials::frost_palette(tokens);
        let on_apply = cx.listener(|panel, _, _, cx| {
            let value = panel.accent_state.read(cx).value();
            let hex = value.trim();
            panel.appearance.accent = if hex.is_empty() {
                None
            } else if let Ok(color) = hex.parse::<crate::theme::Color>()
                && hex.len() == 7
            {
                Some(color)
            } else {
                panel.status =
                    Some("Enter a colour as #RRGGBB or leave it empty for the theme.".into());
                cx.notify();
                return;
            };
            panel.apply_pending_config(cx);
        });

        let reduced_transparency = self.appearance.reduced_transparency;
        let high_contrast = self.appearance.high_contrast;
        let power_saver = self.appearance.power_saver;
        let reduced_motion = self.appearance.reduced_motion;

        let on_toggle_reduced_transparency = cx.listener(move |panel, _, _, cx| {
            panel.appearance.reduced_transparency = !reduced_transparency;
            cx.notify();
        });
        let on_toggle_high_contrast = cx.listener(move |panel, _, _, cx| {
            panel.appearance.high_contrast = !high_contrast;
            cx.notify();
        });
        let on_toggle_power_saver = cx.listener(move |panel, _, _, cx| {
            panel.appearance.power_saver = !power_saver;
            cx.notify();
        });
        let on_toggle_reduced_motion = cx.listener(move |panel, _, _, cx| {
            panel.appearance.reduced_motion = !reduced_motion;
            cx.notify();
        });

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_color(secondary)
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Appearance"),
            )
            .child(toggle_row(
                "Reduced transparency",
                self.appearance.reduced_transparency,
                on_toggle_reduced_transparency,
                tokens,
            ))
            .child(toggle_row(
                "High contrast",
                self.appearance.high_contrast,
                on_toggle_high_contrast,
                tokens,
            ))
            .child(toggle_row(
                "Power saver",
                self.appearance.power_saver,
                on_toggle_power_saver,
                tokens,
            ))
            .child(toggle_row(
                "Reduced motion",
                self.appearance.reduced_motion,
                on_toggle_reduced_motion,
                tokens,
            ))
            .child(toggle_row(
                "Use wallpaper accent",
                self.appearance.wallpaper_accent,
                cx.listener(|panel, _, _, cx| {
                    panel.appearance.wallpaper_accent = !panel.appearance.wallpaper_accent;
                    cx.notify();
                }),
                tokens,
            ))
            .child(toggle_row(
                "Cursor halo",
                self.appearance.cursor_halo,
                cx.listener(|panel, _, _, cx| {
                    panel.appearance.cursor_halo = !panel.appearance.cursor_halo;
                    cx.notify();
                }),
                tokens,
            ))
            .child(div().text_color(ink).child("Accent colour"))
            .child(self.accent_choices(tokens, cx))
            .child(div().text_color(secondary).text_size(px(13.)).child(
                if self.appearance.wallpaper_accent {
                    "Wallpaper fallback (#RRGGBB)"
                } else {
                    "Custom colour (#RRGGBB)"
                },
            ))
            .child(text_field(&self.accent_state, tokens, window, cx))
            .child(
                div()
                    .text_color(secondary)
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Materials"),
            )
            .child(self.tuning_row(Tuning::GlassOpacity, tokens, ink, secondary, cx))
            .child(self.tuning_row(Tuning::FrostOpacity, tokens, ink, secondary, cx))
            .child(self.tuning_row(Tuning::MinCornerRadius, tokens, ink, secondary, cx))
            .child(
                div()
                    .self_start()
                    .debug_selector(|| "apply-appearance".to_owned())
                    .child(button::droplet(
                        "apply-appearance",
                        "Apply Appearance",
                        "Apply Appearance",
                        button::Tone::Accent,
                        None,
                        true,
                        tokens,
                        on_apply,
                    )),
            )
    }

    /// One tuning setting: its value, slider, a way back to auto,
    /// and what the shell draws with it now.
    fn tuning_row(
        &self,
        tuning: Tuning,
        tokens: &Tokens,
        ink: gpui::Rgba,
        secondary: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let knob = tuning.knob(&self.appearance);
        let auto = tuning.auto(tokens);
        let unit = tuning.unit();
        // Glass is the bar's material, so its caption reports the bar's
        // tokens. The others report this panel's.
        let caption = match tuning {
            Tuning::GlassOpacity => tuning.caption(&self.shell.read(cx).bar_backdrop_tokens()),
            Tuning::FrostOpacity | Tuning::MinCornerRadius => tuning.caption(tokens),
        };
        let value = match knob {
            Knob::Auto => format!("Auto ({auto}{unit})"),
            Knob::Set(value) => format!("{value}{unit}"),
        };
        let label = tuning.label();
        let (slider_id, auto_id) = tuning.ids();
        let set_level = cx.listener(move |panel, value: &u8, _, cx| {
            *tuning.knob_mut(&mut panel.appearance) = Knob::Set(*value);
            cx.notify();
        });
        level::Well::new(format!("{slider_id}-well"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .text_color(ink)
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .min_w(px(72.))
                            .text_right()
                            .text_color(secondary)
                            .child(value),
                    )
                    .child(
                        div()
                            .debug_selector(|| auto_id.to_owned())
                            .child(button::button(
                                auto_id,
                                format!("{label} follows the theme"),
                                "Auto",
                                Some(knob == Knob::Auto),
                                true,
                                tokens,
                                cx.listener(move |panel, _, _, cx| {
                                    *tuning.knob_mut(&mut panel.appearance) = Knob::Auto;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(slider::ranged_slider(
                slider_id,
                label,
                Some(knob.value().unwrap_or(auto)),
                0..=tuning.max(),
                move |value, window, cx| set_level(&value, window, cx),
                tokens,
            ))
            .child(
                div()
                    .pt_1()
                    .text_size(px(12.0))
                    .text_color(secondary)
                    .child(caption),
            )
            .build(tokens)
    }

    /// Display preferences and the scheduled color adjustment.
    fn displays_page(
        &mut self,
        tokens: &crate::theme::Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, ink, secondary) = materials::frost_palette(tokens);
        let on_apply = cx.listener(|panel, _, _, cx| {
            let output = panel.bar_output_state.read(cx).value().trim().to_owned();
            panel.shell_settings.bar_output = (!output.is_empty()).then_some(output);
            panel.apply_pending_config(cx);
        });

        let (output_names, current_bar_output) = {
            let shell = self.shell.read(cx);
            (shell.output_names(), shell.current_bar_output())
        };
        let on_auto_output = cx.listener(|panel, _, _, cx| {
            panel.pending_bar_output = Some(String::new());
            panel.shell_settings.bar_output = None;
            cx.notify();
        });
        let mut output_buttons = div()
            .id("bar-output")
            .role(Role::RadioGroup)
            .aria_label("Bar output")
            .flex()
            .flex_wrap()
            .gap_1()
            .child(output_choice(
                "bar-output-auto".to_owned(),
                "Automatic".to_owned(),
                self.shell_settings.bar_output.is_none(),
                on_auto_output,
                tokens,
            ));
        for output in output_names {
            let selected = self.shell_settings.bar_output.as_deref() == Some(output.as_str());
            let output_for_click = output.clone();
            let on_output = cx.listener(move |panel, _, _, cx| {
                panel.pending_bar_output = Some(output_for_click.clone());
                panel.shell_settings.bar_output = Some(output_for_click.clone());
                cx.notify();
            });
            output_buttons = output_buttons.child(output_choice(
                format!("bar-output-{output}"),
                output,
                selected,
                on_output,
                tokens,
            ));
        }

        div().flex().flex_col().gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div().text_color(ink).font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Bar output"),
                    )
                    .child(
                        div()
                            .debug_selector(|| "current-bar-output".to_owned())
                            .text_color(secondary)
                            .text_size(px(13.))
                            .child(match current_bar_output {
                                Some(output) => format!("Current display · {output}"),
                                None => "Waiting for a display".to_owned(),
                            }),
                    )
                    .child(output_buttons)
                    .child(
                        div().text_color(secondary).text_size(px(13.))
                            .child("Preferred output name (blank for automatic)"),
                    )
                    .child(text_field(&self.bar_output_state, tokens, window, cx))
                    .child(
                        div()
                            .text_color(secondary)
                            .text_size(px(13.))
                            .child("Automatic keeps the current display until it disconnects. A preferred display takes priority when available."),
                    ),
            )
            .child(div().self_start().child(button::droplet(
                "apply-displays",
                "Apply Displays",
                "Apply Displays",
                button::Tone::Accent,
                None,
                true,
                tokens,
                on_apply,
            )))
            .child(self.night_light_row(tokens, cx))
            .when_some(
                self.color_config.as_ref().zip(self.color_telemetry.as_ref()),
                |el, (config, telemetry)| {
                    let entity = cx.entity().clone();
                    let entity_sdr = entity.clone();
                    let entity_peak_toggle = entity.clone();
                    let entity_peak = entity.clone();
                    let entity_tone = entity.clone();
                    let entity_night = entity.clone();
                    let entity_auto = entity.clone();
                    let entity_compare = entity.clone();
                    let default_peak = telemetry.edid.effective_peak_nits();
                    let actions = color_section::ColorActions {
                        on_mode: Box::new(move |mode, _, cx| {
                            entity.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    cfg.mode = mode;
                                    panel.color_warnings = cfg.validate_and_clamp();
                                    cx.notify();
                                }
                            });
                        }),
                        on_sdr_white_delta: Box::new(move |delta, _, cx| {
                            entity_sdr.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    cfg.sdr_white_in_hdr_nits += delta;
                                    panel.color_warnings = cfg.validate_and_clamp();
                                    cx.notify();
                                }
                            });
                        }),
                        on_peak_override_toggle: Box::new(move |_, cx| {
                            entity_peak_toggle.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    cfg.peak_luminance_nits = match cfg.peak_luminance_nits {
                                        Some(_) => None,
                                        None => Some(default_peak),
                                    };
                                    panel.color_warnings = cfg.validate_and_clamp();
                                    cx.notify();
                                }
                            });
                        }),
                        on_peak_delta: Box::new(move |delta, _, cx| {
                            entity_peak.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    if let Some(peak) = &mut cfg.peak_luminance_nits {
                                        *peak += delta;
                                    }
                                    panel.color_warnings = cfg.validate_and_clamp();
                                    cx.notify();
                                }
                            });
                        }),
                        on_tone_map: Box::new(move |tone, _, cx| {
                            entity_tone.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    cfg.tone_map = tone;
                                    cx.notify();
                                }
                            });
                        }),
                        on_night_light_delta: Box::new(move |delta, _, cx| {
                            entity_night.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    let next = i64::from(cfg.night_light_kelvin) + i64::from(delta);
                                    cfg.night_light_kelvin = next.max(0) as u32;
                                    panel.color_warnings = cfg.validate_and_clamp();
                                    cx.notify();
                                }
                            });
                        }),
                        on_auto_hdr_toggle: Box::new(move |_, cx| {
                            entity_auto.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    cfg.auto_hdr.enabled = !cfg.auto_hdr.enabled;
                                    cx.notify();
                                }
                            });
                        }),
                        on_edid_compare_toggle: Box::new(move |_, cx| {
                            entity_compare.update(cx, |panel, cx| {
                                if let Some(cfg) = &mut panel.color_config {
                                    cfg.use_edid_defaults = !cfg.use_edid_defaults;
                                    cx.notify();
                                }
                            });
                        }),
                    };
                    el.child(color_section::render(
                        config,
                        telemetry,
                        &self.color_warnings,
                        tokens,
                        actions,
                    ))
                },
            )
    }

    /// The Shell page. It owns the bar layout choices.
    fn shell_page(
        &mut self,
        tokens: &crate::theme::Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, ink, secondary) = materials::frost_palette(tokens);
        let on_apply = cx.listener(|panel, _, _, cx| {
            panel.apply_pending_config(cx);
        });

        let dock_max_items = self
            .shell_settings
            .dock_max_items
            .clamp(1, u32::from(MAX_DOCK_ITEMS)) as u8;
        let set_dock_limit = cx.listener(|panel, value: &u8, _, cx| {
            panel.shell_settings.dock_max_items = u32::from(*value);
            cx.notify();
        });
        let clock_24 = self.shell_settings.clock_format;
        let date_display = self.shell_settings.date_display;
        let on_clock_24 = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.clock_format =
                crate::services::shell_config::ClockFormat::TwentyFourHour;
            cx.notify();
        });
        let on_clock_12 = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.clock_format =
                crate::services::shell_config::ClockFormat::TwelveHour;
            cx.notify();
        });
        let on_date_short = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.date_display = crate::services::shell_config::DateDisplay::Short;
            cx.notify();
        });
        let on_date_long = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.date_display = crate::services::shell_config::DateDisplay::Long;
            cx.notify();
        });
        let on_date_hidden = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.date_display = crate::services::shell_config::DateDisplay::Hidden;
            cx.notify();
        });
        let _ = (clock_24, date_display);

        let show_keyboard_layout = self.shell_settings.show_keyboard_layout;
        let show_volume = self.shell_settings.show_volume;
        let show_brightness = self.shell_settings.show_brightness;
        let show_battery = self.shell_settings.show_battery;
        let always_show_battery = self.shell_settings.always_show_battery_on_bar;
        let show_media = self.shell_settings.show_media;
        let show_tray = self.shell_settings.show_tray;
        let show_dock = self.shell_settings.show_dock;
        let show_launcher = self.shell_settings.show_launcher;
        let clipboard_history = self.shell_settings.clipboard_history;

        let shell = self.shell.read(cx);
        let favorites = shell
            .shell_config
            .shell
            .dock_pins
            .iter()
            .map(|id| {
                let name = shell
                    .app_catalog()
                    .get(id)
                    .map_or_else(|| id.clone(), |entry| entry.name.clone());
                (id.clone(), name)
            })
            .collect::<Vec<_>>();
        let mut dock_pins = div().flex().flex_col().gap_1();
        if !favorites.is_empty() {
            dock_pins = dock_pins.child(
                div()
                    .text_sm()
                    .text_color(secondary)
                    .child("Dock favorites"),
            );
        }
        for (id, name) in favorites {
            dock_pins = dock_pins.child(
                Row::new(format!("remove-dock-pin-{id}"), name.clone())
                    .aria_label(format!("Remove {name} from dock"))
                    .trailing_label("Remove")
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel
                            .shell
                            .update(cx, |shell, cx| shell.set_dock_pin(&id, false, cx));
                    }))
                    .build(tokens),
            );
        }

        let on_toggle_keyboard_layout = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_keyboard_layout = !show_keyboard_layout;
            cx.notify();
        });
        let on_toggle_volume = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_volume = !show_volume;
            cx.notify();
        });
        let on_toggle_brightness = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_brightness = !show_brightness;
            cx.notify();
        });
        let on_toggle_battery = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_battery = !show_battery;
            cx.notify();
        });
        let on_toggle_always_show_battery = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.always_show_battery_on_bar = !always_show_battery;
            cx.notify();
        });
        let on_toggle_media = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_media = !show_media;
            cx.notify();
        });
        let on_toggle_tray = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_tray = !show_tray;
            cx.notify();
        });
        let on_toggle_dock = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_dock = !show_dock;
            cx.notify();
        });
        let on_toggle_launcher = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.show_launcher = !show_launcher;
            cx.notify();
        });
        let on_toggle_clipboard_history = cx.listener(move |panel, _, _, cx| {
            panel.shell_settings.clipboard_history = !clipboard_history;
            cx.notify();
        });

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_color(secondary)
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Shell"),
            )
            .child(
                controls::segmented("clock-format", tokens)
                    .with_choice(
                        "clock-24",
                        "24-hour",
                        self.shell_settings.clock_format
                            == crate::services::shell_config::ClockFormat::TwentyFourHour,
                        on_clock_24,
                    )
                    .with_choice(
                        "clock-12",
                        "12-hour",
                        self.shell_settings.clock_format
                            == crate::services::shell_config::ClockFormat::TwelveHour,
                        on_clock_12,
                    )
                    .finish()
                    .debug_selector(|| "clock-format".to_owned()),
            )
            .child(
                controls::segmented("date-display", tokens)
                    .with_choice(
                        "date-short",
                        "Short date",
                        self.shell_settings.date_display
                            == crate::services::shell_config::DateDisplay::Short,
                        on_date_short,
                    )
                    .with_choice(
                        "date-long",
                        "Long date",
                        self.shell_settings.date_display
                            == crate::services::shell_config::DateDisplay::Long,
                        on_date_long,
                    )
                    .with_choice(
                        "date-hidden",
                        "No date",
                        self.shell_settings.date_display
                            == crate::services::shell_config::DateDisplay::Hidden,
                        on_date_hidden,
                    )
                    .finish()
                    .debug_selector(|| "date-display".to_owned()),
            )
            .child(
                level::Well::new("dock-item-limit-well")
                    .child(
                        div()
                            .pb_2()
                            .text_color(ink)
                            .child(format!("Dock items · {dock_max_items}")),
                    )
                    .child(slider::ranged_slider(
                        "dock-item-limit",
                        "Dock items",
                        Some(dock_max_items),
                        1..=MAX_DOCK_ITEMS,
                        move |value, window, cx| set_dock_limit(&value, window, cx),
                        tokens,
                    ))
                    .build(tokens),
            )
            .child(toggle_row(
                "Keyboard layout",
                self.shell_settings.show_keyboard_layout,
                on_toggle_keyboard_layout,
                tokens,
            ))
            .child(toggle_row(
                "Volume",
                self.shell_settings.show_volume,
                on_toggle_volume,
                tokens,
            ))
            .child(toggle_row(
                "Brightness",
                self.shell_settings.show_brightness,
                on_toggle_brightness,
                tokens,
            ))
            .child(toggle_row(
                "Battery in system menu",
                self.shell_settings.show_battery,
                on_toggle_battery,
                tokens,
            ))
            .child(toggle_row(
                "Always show battery on bar",
                self.shell_settings.always_show_battery_on_bar,
                on_toggle_always_show_battery,
                tokens,
            ))
            .child(toggle_row(
                "Media",
                self.shell_settings.show_media,
                on_toggle_media,
                tokens,
            ))
            .child(toggle_row(
                "System tray",
                self.shell_settings.show_tray,
                on_toggle_tray,
                tokens,
            ))
            .child(toggle_row(
                "Dock",
                self.shell_settings.show_dock,
                on_toggle_dock,
                tokens,
            ))
            .when(
                !self.shell.read(cx).shell_config.shell.dock_pins.is_empty(),
                |page| page.child(dock_pins),
            )
            .child(toggle_row(
                "Show Apps button",
                self.shell_settings.show_launcher,
                on_toggle_launcher,
                tokens,
            ))
            .child(toggle_row(
                "Clipboard history (in memory only)",
                self.shell_settings.clipboard_history,
                on_toggle_clipboard_history,
                tokens,
            ))
            .child(toggle_row(
                "Weather for Lima (wttr.in)",
                self.shell_settings.show_weather,
                cx.listener(|panel, _, _, cx| {
                    panel.shell_settings.show_weather = !panel.shell_settings.show_weather;
                    cx.notify();
                }),
                tokens,
            ))
            .child(toggle_row(
                "Show Caps Lock and Num Lock",
                self.shell_settings.show_lock_keys,
                cx.listener(|panel, _, _, cx| {
                    panel.shell_settings.show_lock_keys = !panel.shell_settings.show_lock_keys;
                    cx.notify();
                }),
                tokens,
            ))
            .child(toggle_row(
                "Reveal dock at the bottom edge",
                self.shell_settings.dock_edge_reveal,
                cx.listener(|panel, _, _, cx| {
                    panel.shell_settings.dock_edge_reveal = !panel.shell_settings.dock_edge_reveal;
                    cx.notify();
                }),
                tokens,
            ))
            .child(div().self_start().child(button::droplet(
                "apply-shell",
                "Apply Shell",
                "Apply Shell",
                button::Tone::Accent,
                None,
                true,
                tokens,
                on_apply,
            )))
    }
}

// region:    --- Tuning

impl Tuning {
    fn label(self) -> &'static str {
        match self {
            Self::GlassOpacity => "Glass opacity",
            Self::FrostOpacity => "Frost opacity",
            Self::MinCornerRadius => "Smallest corner radius",
        }
    }

    fn ids(self) -> (&'static str, &'static str) {
        match self {
            Self::GlassOpacity => ("glass-opacity", "glass-opacity-auto"),
            Self::FrostOpacity => ("frost-opacity", "frost-opacity-auto"),
            Self::MinCornerRadius => ("min-corner-radius", "min-corner-radius-auto"),
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::GlassOpacity | Self::FrostOpacity => "%",
            Self::MinCornerRadius => " px",
        }
    }

    fn max(self) -> u8 {
        match self {
            Self::GlassOpacity | Self::FrostOpacity => 100,
            Self::MinCornerRadius => MAX_MIN_CORNER_RADIUS,
        }
    }

    fn knob(self, appearance: &AppearanceSettings) -> Knob {
        match self {
            Self::GlassOpacity => appearance.glass_opacity,
            Self::FrostOpacity => appearance.frost_opacity,
            Self::MinCornerRadius => appearance.min_corner_radius,
        }
    }

    fn knob_mut(self, appearance: &mut AppearanceSettings) -> &mut Knob {
        match self {
            Self::GlassOpacity => &mut appearance.glass_opacity,
            Self::FrostOpacity => &mut appearance.frost_opacity,
            Self::MinCornerRadius => &mut appearance.min_corner_radius,
        }
    }

    /// The value `"auto"` stands for: the token's own.
    fn auto(self, tokens: &Tokens) -> u8 {
        let meniscus = tokens.meniscus();
        match self {
            Self::GlassOpacity => meniscus.glass.opacity.percent(),
            Self::FrostOpacity => meniscus.frost.popover_opacity.percent(),
            Self::MinCornerRadius => meniscus.radii.minimum.round().clamp(0., 255.) as u8,
        }
    }

    /// What the shell draws with the applied setting.
    fn caption(self, tokens: &Tokens) -> String {
        let preferences = tokens.preferences();
        let solid = preferences.reduced_transparency || preferences.high_contrast;
        let (surface, drawn) = match self {
            Self::GlassOpacity => ("The bar", tokens.opacity.glass),
            Self::FrostOpacity => ("This panel", tokens.opacity.frost),
            Self::MinCornerRadius => {
                return format!("Corners inside panels are {} px.", tokens.inset_radius());
            }
        };
        if solid {
            "Solid while reduced transparency or high contrast is on.".to_owned()
        } else {
            format!(
                "{surface} is drawn at {drawn}, raised as far as its text needs to read at 4.5:1 over what is behind it."
            )
        }
    }
}

// endregion: --- Tuning

/// One on/off setting: a toggle that flips it.
fn toggle_row(
    label: &str,
    value: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    tokens: &Tokens,
) -> impl IntoElement {
    controls::projective_press(
        toggle::row(format!("toggle-{label}"), label.to_owned(), value, tokens).on_click(on_click),
        tokens,
    )
}

fn output_choice(
    id: String,
    label: String,
    selected: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    tokens: &Tokens,
) -> impl IntoElement {
    Row::new(id, label.clone())
        .role(Role::RadioButton)
        .aria_label(label)
        .aria_toggled(selected)
        .selected(selected)
        .full_width(false)
        .on_click(on_click)
        .build(tokens)
}
