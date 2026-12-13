//! The Hyprland top bar.
//!
//! The bar is one row: workspace chips, the focused window title, and the
//! status cluster. Meniscus assigns the material by attention. The bar chrome
//! is ambient glass because it only frames the work. The workspace chips are
//! utility glass because they are scanned and clicked. The focused workspace
//! keeps its translucent face while idle chips blend into the bar.
//!
//! Every surface keeps its hierarchy in every fallback. Reduced transparency,
//! high contrast, and power saving change the fill and the edge, never the
//! layout or the actions.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::{
    Animation, AnimationExt, Bounds, Context, Div, FontWeight, IntoElement, SharedString, TextRun,
    Window, div, point, prelude::*, px, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::domain::WorkspaceId;
use crate::services::state_sync::ConnectionStatus;
use crate::theme::{Card, ControlState, MaterialType, Tokens, controls, materials};
use crate::ui::shell::{BAR_NAMESPACE, ShellApp};
use crate::ui::{emerge, system_menu};

/// Height of the bar in logical pixels.
pub const BAR_HEIGHT: f32 = 36.0;

/// Maximum number of characters shown for the focused window title.
pub const MAX_TITLE_CHARS: usize = 60;

const MAX_MEDIA_CHARS: usize = 24;

/// Height of a workspace chip. This is also the pointer hit target.
pub const CHIP_HEIGHT: f32 = 28.0;

/// Body text size.
pub const BODY_SIZE: f32 = 13.0;

/// The desktop reference uses larger symbols on the bar than inside a menu.
pub(in crate::ui) fn bar_icon(name: IconName, ink: gpui_kit::Rgba) -> gpui_kit::Svg {
    system_menu::icon(name, ink).size(px(18.))
}

/// Keep the utility tint and its contrast-checked ink together. The selected
/// chip and an open menu trigger share this face. High contrast keeps the
/// selection outline and the idle edge.
pub(in crate::ui) fn bar_face(
    selected: bool,
    tokens: &Tokens,
) -> (gpui_kit::Rgba, gpui_kit::Rgba, gpui_kit::Rgba) {
    let high_contrast = tokens.preferences().high_contrast;
    let state = if high_contrast && selected {
        ControlState::Selected
    } else {
        ControlState::Resting
    };
    let (fill, edge, ink) = materials::resolve_style(state, MaterialType::Utility, tokens);
    if high_contrast {
        return (fill, edge.unwrap_or(fill), ink);
    }
    let clear = gpui_kit::Rgba { a: 0., ..fill };
    if selected {
        (fill, clear, ink)
    } else {
        (clear, clear, materials::bar_inks(tokens).0)
    }
}

/// One workspace chip in the strip.
struct Chip {
    id: WorkspaceId,
    label: String,
    gaming: Option<u32>,
    focused: bool,
    failed: bool,
}

/// Render the bar.
pub fn render(
    shell: &mut ShellApp,
    window: &mut Window,
    cx: &mut Context<ShellApp>,
) -> impl IntoElement {
    let tokens = shell.bar_tokens(window);
    let bounds = Bounds::new(
        point(px(0.), px(0.)),
        size(window.viewport_size().width, px(BAR_HEIGHT)),
    );
    let backdrop = shell.refraction_backdrop(BAR_NAMESPACE, &tokens);
    let refraction = shell.bar_refraction.image(
        backdrop,
        Card {
            left: 0.,
            top: 0.,
            width: bounds.size.width.into(),
            height: BAR_HEIGHT,
            radius: 0.,
            pointer: None,
        },
        bounds.size,
        &tokens,
        window,
        cx,
    );
    let settings = shell.shell_config().shell.clone();
    let chips = workspace_chips(shell);
    let (title, app_name) = focused_window(shell);
    let status = shell.status().clone();
    let notice = shell
        .osd
        .notice()
        .map(|notice| (notice.text(), notice.failure().is_some()));
    let notification = shell.notification_announcement();
    let media = shell
        .device_state()
        .media_players()
        .next()
        .filter(|_| settings.show_media)
        .map(|player| {
            (
                player.player.clone(),
                player.title.clone(),
                player.artist.clone(),
                matches!(
                    player.status,
                    crate::services::device_state::PlaybackStatus::Playing
                ),
            )
        });

    let (rim_dark, rim_light) =
        materials::panel_rim_lines(tokens.meniscus().glass.rim, tokens.fallbacks.edge, &tokens);
    let tint = materials::bar_background(&tokens);
    let refracts = refraction.is_some();
    let backdrop = refraction.map(|refraction| {
        div()
            .absolute()
            .inset_0()
            .child(materials::refraction_layer(refraction))
            .child(div().absolute().inset_0().bg(tint))
    });
    let bar = shell.bar_light.track(
        div()
            .id("bar-light-input")
            .role(gpui_kit::Role::Toolbar)
            .aria_label("Top bar")
            .a11y_synthetic_children(move |tree| {
                let (text, urgent) = notice.unwrap_or_default();
                let osd = live_status(text, urgent);
                let id = tree.synthetic_node_id("shell-feedback");
                tree.push_child(id, osd);
                let id = tree.synthetic_node_id("desktop-notification");
                tree.push_child(id, live_status(notification.unwrap_or_default(), false));
            })
            .relative()
            .h(px(BAR_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .when(!refracts, |bar| bar.bg(tint))
            .border_b_1()
            .border_color(materials::bar_edge(&tokens))
            .children(backdrop)
            .children(shell.bar_light.halo(0., &tokens))
            .children(rim_light.map(|light| {
                shell
                    .bar_light
                    .clone()
                    .with_rim_reach(tokens.controls.lighting.rim_light_reach)
                    .rim(0., light, rim_dark)
            }))
            .child(render_workspaces(&chips, &tokens, cx))
            .child(render_title(title, app_name, &tokens))
            .children(
                settings
                    .show_launcher
                    .then(|| render_launcher_button(shell, &tokens, cx)),
            )
            .child(render_status(status, media, &tokens, window, cx))
            .child(system_menu::render_sensor_trigger(shell, &tokens, cx))
            .child(system_menu::render_trigger(shell, &tokens, cx)),
        bounds,
        &tokens,
    );
    div().size_full().font(materials::ui_font(cx)).child(bar)
}

fn live_status(text: String, urgent: bool) -> accesskit::Node {
    let mut node = accesskit::Node::new(accesskit::Role::Status);
    node.set_label(text);
    node.set_live(if urgent {
        accesskit::Live::Assertive
    } else {
        accesskit::Live::Polite
    });
    node
}

/// Build the workspace chips from the confirmed state.
fn workspace_chips(shell: &ShellApp) -> Vec<Chip> {
    let state = shell.state();
    let active = state.active_workspace();
    let failed = shell.failed_workspace();
    state
        .workspaces()
        .map(|workspace| {
            let id = workspace.id();
            Chip {
                id,
                label: workspace
                    .name()
                    .map(|name| name.to_owned())
                    .unwrap_or_else(|| workspace.number().to_string()),
                gaming: state.gaming_over(id).then(|| workspace.number()),
                focused: active == Some(id),
                failed: failed == Some(id),
            }
        })
        .collect()
}

/// The focused window title and its application display name.
fn focused_window(shell: &ShellApp) -> (Option<String>, Option<String>) {
    let state = shell.state();
    let Some(window) = state
        .focused_window()
        .and_then(|id| state.window(id))
        .filter(|window| window.workspace() == state.active_workspace())
    else {
        return (None, None);
    };
    let title = truncate_title(window.title());
    let app_name = window
        .app_id()
        .map(|value| shell.app_catalog().display_name_for_class(value))
        .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(&title));
    (Some(title), app_name)
}

/// Render the workspace strip.
fn render_workspaces(
    chips: &[Chip],
    tokens: &Tokens,
    cx: &mut Context<ShellApp>,
) -> impl IntoElement {
    let mut strip = div()
        .flex()
        .items_center()
        .gap_1()
        .debug_selector(|| "bar-workspaces".to_owned());
    for chip in chips {
        strip = strip.child(render_chip(chip, tokens, cx));
    }
    strip
}

/// Render one workspace chip.
fn render_chip(chip: &Chip, tokens: &Tokens, cx: &mut Context<ShellApp>) -> impl IntoElement {
    let kind = MaterialType::Utility;
    let (bg, border, text) = bar_face(chip.focused, tokens);
    let (hover_bg, _, _) = materials::resolve_style(ControlState::Hovered, kind, tokens);
    let (pressed_bg, _, _) = materials::resolve_style(ControlState::Pressed, kind, tokens);
    // A failed request marks the chip's edge in the danger tone. The OSD
    // pill carries the sentence, so the chip keeps its width.
    let border = if chip.failed {
        materials::to_rgba(tokens.colors.danger)
    } else {
        border
    };
    let id = chip.id;

    let on_click = cx.listener(move |shell, _, _, cx| {
        shell.request_workspace(id);
        cx.notify();
    });
    let on_key = cx.listener(move |shell, event: &gpui_kit::KeyDownEvent, _, cx| {
        let key = event.keystroke.key.as_str();
        if key == "enter" || key == " " || key == "space" {
            shell.request_workspace(id);
            cx.notify();
        }
    });

    let element = div()
        .id(("workspace", id.value()))
        .relative()
        .h(px(CHIP_HEIGHT))
        .min_w(px(CHIP_HEIGHT))
        .justify_center()
        .px_2()
        .rounded(px(tokens.radii.chip))
        .flex()
        .items_center()
        .text_color(text)
        .text_size(px(BODY_SIZE))
        .font_weight(if chip.focused {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        // The chip keeps its edge, drawn or not, so its ring stands the same
        // distance off it.
        .border_1()
        .border_color(border);
    let element = controls::control_face_projective(
        element,
        tokens.radii.chip,
        tokens,
        [bg, hover_bg, pressed_bg],
    )
    .on_click(on_click)
    .on_key_down(on_key)
    .when_some(chip.gaming, |chip, number| {
        chip.role(gpui_kit::Role::Button)
            .aria_label(format!("Gaming over workspace {number}"))
            .child(controls::press_content(
                bar_icon(IconName::Joystick, text),
                tokens,
            ))
    })
    .when(chip.gaming.is_none(), |element| {
        element.child(controls::press_content(chip.label.clone(), tokens))
    });
    // Keyboard focus is the ring that stands off the chip, never a change
    // of its border.
    controls::projective_press(
        controls::focus_ring(element, tokens.radii.chip, tokens),
        tokens,
    )
}

/// Render the focused window title.
fn render_title(
    title: Option<String>,
    app_name: Option<String>,
    tokens: &Tokens,
) -> impl IntoElement {
    let (ink, secondary) = materials::bar_inks(tokens);

    let mut cluster = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap_2()
        .overflow_hidden()
        .debug_selector(|| "bar-title".to_owned());
    if let Some(app_name) = app_name {
        cluster = cluster.child(
            div()
                .text_color(secondary)
                .text_size(px(BODY_SIZE))
                .child(app_name),
        );
    }
    match title {
        Some(title) => {
            cluster = cluster.child(
                div()
                    .text_color(ink)
                    .text_size(px(BODY_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        }
        None => {
            cluster = cluster.child(
                div()
                    .text_color(secondary)
                    .text_size(px(BODY_SIZE))
                    .child("No active window"),
            );
        }
    }
    cluster
}

/// Render the application launcher button.
fn render_launcher_button(
    shell: &ShellApp,
    tokens: &Tokens,
    cx: &mut Context<ShellApp>,
) -> impl IntoElement {
    emerge::bar_trigger(
        "launcher-button-fade",
        materials::projective_control("launcher-button", tokens, ControlState::Resting)
            .aria_label("Apps")
            .when(!shell.launcher_visible(), |button| {
                crate::ui::tooltip::attach(button, "apps", "Apps".into(), cx)
            })
            .child(controls::press_content(
                bar_icon(IconName::Grid2x2, materials::bar_inks(tokens).0),
                tokens,
            )),
        shell.launcher_visible(),
        tokens,
        cx,
        |shell, bounds, window, cx| {
            shell.toggle_launcher(
                emerge::OverlayAnchor::from_bar(bounds, window, cx, shell),
                cx,
            );
            cx.notify();
        },
    )
}

fn media_prefix_end(label: &str) -> Option<usize> {
    label
        .grapheme_indices(true)
        .nth(MAX_MEDIA_CHARS)
        .map(|(index, _)| index)
}

fn media_scroll_progress(elapsed: f32, pause: Duration, scroll_seconds: f32) -> f32 {
    ((elapsed - pause.as_secs_f32()) / scroll_seconds).clamp(0.0, 1.0)
}

fn render_media_label(
    label: String,
    tokens: &Tokens,
    window: &Window,
    cx: &Context<ShellApp>,
) -> Div {
    let label = label.replace(['\n', '\r'], " ");
    let viewport = div().whitespace_nowrap().overflow_hidden();
    let Some(prefix_end) = media_prefix_end(&label) else {
        return viewport.child(label);
    };
    if tokens.preferences().reduced_motion {
        return viewport.child(label[..prefix_end].to_owned());
    }

    let font = materials::ui_font(cx);
    let measure = |text: SharedString| {
        let len = text.len();
        window
            .text_system()
            .shape_line(
                text,
                px(BODY_SIZE),
                &[TextRun {
                    len,
                    font: font.clone(),
                    color: Default::default(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
            .width()
    };
    let viewport_width = measure(label[..prefix_end].to_owned().into());
    let label = SharedString::from(label);
    let label_width = measure(label.clone());
    let distance = label_width - viewport_width;
    if distance <= px(0.0) {
        return viewport.child(label);
    }
    let marquee = tokens.motion.marquee;
    let scroll_seconds = f32::from(distance) / marquee.speed;
    let cycle = marquee.pause + Duration::from_secs_f32(scroll_seconds);
    let animation = Animation::new(cycle)
        .repeat()
        .with_max_fps(30.0)
        .with_easing(move |phase| {
            media_scroll_progress(phase * cycle.as_secs_f32(), marquee.pause, scroll_seconds)
        });

    viewport.w(viewport_width).flex_shrink_0().child(
        div()
            .relative()
            .w(label_width)
            .child(label.clone())
            .with_animation(label, animation, move |text, progress| {
                text.left(-(distance * progress))
            }),
    )
}

/// Render the status cluster: the connection state and the media control.
///
/// Feedback never appears here. The OSD pill under the bar shows it, so the
/// bar's layout does not change when something happens (HIG 7.1).
fn render_status(
    status: ConnectionStatus,
    media: Option<(String, String, String, bool)>,
    tokens: &Tokens,
    window: &Window,
    cx: &mut Context<ShellApp>,
) -> impl IntoElement {
    let (ink, secondary) = materials::bar_inks(tokens);

    let mut cluster = div()
        .min_w(px(0.))
        .overflow_hidden()
        .flex()
        .items_center()
        .gap_2()
        .debug_selector(|| "bar-status".to_owned());
    if let Some(label) = status.label() {
        cluster = cluster.child(
            div()
                .text_color(secondary)
                .text_size(px(BODY_SIZE))
                .child(label.to_owned()),
        );
    }
    if let Some((player, title, artist, playing)) = media {
        let label = if title.is_empty() {
            player.clone()
        } else if artist.is_empty() {
            title.clone()
        } else {
            format!("{title} - {artist}")
        };
        let action_label = if playing { "Pause" } else { "Play" };
        let player_name = player.clone();
        let on_click = cx.listener(move |shell, _, _, cx| {
            shell.media_play_pause(player_name.clone());
            cx.notify();
        });
        // The play and pause control is a button like the rest of the bar,
        // so it carries the same face and the same press depth.
        let kind = MaterialType::Utility;
        let (bg, _, _) = bar_face(false, tokens);
        let (hover_bg, _, _) = materials::resolve_style(ControlState::Hovered, kind, tokens);
        let (pressed_bg, _, _) = materials::resolve_style(ControlState::Pressed, kind, tokens);
        cluster = cluster.child(
            div()
                .id("media-control")
                .flex()
                .items_center()
                .gap_1()
                .text_color(secondary)
                .text_size(px(BODY_SIZE))
                .child(controls::projective_press(
                    controls::control_face_projective(
                        div()
                            .id("media-playpause")
                            .size(px(CHIP_HEIGHT))
                            .flex()
                            .justify_center()
                            .items_center()
                            .on_click(on_click)
                            .aria_label(action_label),
                        tokens.radii.chip,
                        tokens,
                        [bg, hover_bg, pressed_bg],
                    )
                    .child(controls::press_content(
                        bar_icon(
                            if playing {
                                IconName::Pause
                            } else {
                                IconName::Play
                            },
                            ink,
                        ),
                        tokens,
                    )),
                    tokens,
                ))
                .child(render_media_label(label, tokens, window, cx)),
        );
    }
    cluster
}

/// Truncate a title to the maximum length, appending an ellipsis.
pub fn truncate_title(title: &str) -> String {
    if title.chars().count() <= MAX_TITLE_CHARS {
        title.to_owned()
    } else {
        title.chars().take(MAX_TITLE_CHARS - 1).collect::<String>() + "…"
    }
}

pub fn format_time(
    now: chrono::DateTime<chrono::Local>,
    format: crate::services::shell_config::ClockFormat,
) -> String {
    let pattern = match format {
        crate::services::shell_config::ClockFormat::TwentyFourHour => "%H:%M",
        crate::services::shell_config::ClockFormat::TwelveHour => "%I:%M %p",
    };
    now.format(pattern).to_string()
}

pub fn format_date(
    now: chrono::DateTime<chrono::Local>,
    display: crate::services::shell_config::DateDisplay,
) -> Option<String> {
    let pattern = match display {
        crate::services::shell_config::DateDisplay::Hidden => return None,
        crate::services::shell_config::DateDisplay::Short => "%a %b %d",
        crate::services::shell_config::DateDisplay::Long => "%A, %B %d",
    };
    Some(now.format(pattern).to_string())
}

/// Wait for the next minute and sample local time on the background executor.
pub async fn sample_next_minute(
    clock: chrono::DateTime<chrono::Local>,
    executor: &gpui_kit::BackgroundExecutor,
) -> chrono::DateTime<chrono::Local> {
    executor.timer(seconds_until_next_minute(clock)).await;
    executor.spawn(async { chrono::Local::now() }).await
}

/// How long the clock waits before the next minute boundary.
fn seconds_until_next_minute(now: chrono::DateTime<chrono::Local>) -> Duration {
    use chrono::Timelike;
    seconds_until_next_minute_from_second(u64::from(now.second()))
}

/// Compute the delay from one second inside a minute to the next minute.
fn seconds_until_next_minute_from_second(second: u64) -> Duration {
    Duration::from_secs(60 - second.min(59))
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    fn test_ui_bar_face_selection_and_fallbacks() -> Result<()> {
        // -- Setup & Fixtures
        let mut tokens = Tokens::default();

        // -- Exec & Check
        let (idle, _, _) = bar_face(false, &tokens);
        let (active, edge, _) = bar_face(true, &tokens);
        assert_eq!(idle.a, 0.);
        assert!(active.a > 0. && active.a < 1.);
        assert_eq!(edge.a, 0.);

        let mut preferences = tokens.preferences();
        preferences.reduced_transparency = true;
        tokens.set_preferences(preferences);
        assert_eq!(bar_face(true, &tokens).0.a, 1.);

        preferences.high_contrast = true;
        tokens.set_preferences(preferences);
        assert_eq!(
            bar_face(true, &tokens).1,
            materials::to_rgba(tokens.accent_ink)
        );
        assert_eq!(
            bar_face(false, &tokens).1,
            materials::to_rgba(tokens.fallbacks.edge)
        );
        Ok(())
    }

    #[test]
    fn test_ui_bar_live_status_distinguishes_feedback_urgency() -> Result<()> {
        // -- Exec
        let volume = live_status("Volume 50%".to_owned(), false);
        let failure = live_status("Couldn't change the volume".to_owned(), true);

        // -- Check
        assert_eq!(volume.role(), accesskit::Role::Status);
        assert_eq!(volume.label(), Some("Volume 50%"));
        assert_eq!(volume.live(), Some(accesskit::Live::Polite));
        assert_eq!(failure.live(), Some(accesskit::Live::Assertive));
        Ok(())
    }

    #[test]
    fn test_ui_bar_media_prefix_end_counts_visible_characters() -> Result<()> {
        // -- Setup & Fixtures
        let prefix = "e\u{301}".repeat(MAX_MEDIA_CHARS);

        // -- Exec & Check
        assert_eq!(media_prefix_end(&prefix), None);
        assert_eq!(media_prefix_end(&format!("{prefix}x")), Some(prefix.len()));

        Ok(())
    }

    #[test]
    fn test_ui_bar_media_scroll_progress_holds_at_start_then_moves_linearly() -> Result<()> {
        // -- Exec & Check
        let pause = Tokens::default().motion.marquee.pause;
        assert_eq!(media_scroll_progress(0.0, pause, 2.0), 0.0);
        assert_eq!(media_scroll_progress(1.5, pause, 2.0), 0.0);
        assert_eq!(media_scroll_progress(2.5, pause, 2.0), 0.5);
        assert_eq!(media_scroll_progress(3.5, pause, 2.0), 1.0);

        Ok(())
    }

    #[test]
    fn test_ui_bar_truncate_title_keeps_short_titles() -> Result<()> {
        // -- Exec & Check
        assert_eq!(truncate_title("Hello"), "Hello");

        Ok(())
    }

    #[test]
    fn test_ui_bar_truncate_title_ellipsizes_long_titles() -> Result<()> {
        // -- Setup & Fixtures
        let long = "a".repeat(70);

        // -- Exec
        let out = truncate_title(&long);

        // -- Check
        assert_eq!(out.chars().count(), MAX_TITLE_CHARS);
        assert!(out.ends_with('…'));

        Ok(())
    }

    #[test]
    fn test_ui_bar_truncate_title_keeps_multibyte_text_intact() -> Result<()> {
        // -- Setup & Fixtures
        let long = "é".repeat(70);

        // -- Exec
        let out = truncate_title(&long);

        // -- Check
        assert_eq!(out.chars().count(), MAX_TITLE_CHARS);

        Ok(())
    }

    #[test]
    fn test_ui_bar_seconds_until_next_minute_waits_at_most_one_minute() -> Result<()> {
        // -- Exec
        let delay = seconds_until_next_minute(chrono::Local::now());

        // -- Check
        assert!(delay <= Duration::from_secs(60));
        assert!(delay >= Duration::from_secs(1));

        Ok(())
    }

    #[test]
    fn test_ui_bar_seconds_until_next_minute_from_second_crosses_minute_boundary() -> Result<()> {
        // -- Exec & Check
        assert_eq!(
            seconds_until_next_minute_from_second(0),
            Duration::from_secs(60)
        );
        assert_eq!(
            seconds_until_next_minute_from_second(59),
            Duration::from_secs(1)
        );

        Ok(())
    }

    #[test]
    fn test_ui_bar_format_time_has_two_parts() -> Result<()> {
        // -- Exec
        let time = format_time(chrono::Local::now(), Default::default());

        // -- Check
        let parts: Vec<&str> = time.split(':').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].len(), 2);
        assert_eq!(parts[1].len(), 2);

        Ok(())
    }
}

// endregion: --- Tests
