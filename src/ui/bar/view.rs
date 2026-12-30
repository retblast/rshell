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

use crate::theme::icons::IconName;
use gpui::{
    Animation, AnimationExt, Bounds, Context, Div, FontWeight, IntoElement, SharedString, TextRun,
    Window, div, point, prelude::*, px, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::domain::WorkspaceId;
use crate::services::state_sync::ConnectionStatus;
use crate::theme::{Card, ControlState, Tokens, materials};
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
    shell.configure_surface(window, &tokens, true);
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
    let (title, app_name, shrink_indicator) = focused_window(shell);
    let status = shell.status().clone();
    let notice = shell.osd.notice().map(|notice| {
        (
            notice.text(),
            notice.tone == meniscus_ui::osd::OsdTone::Danger,
        )
    });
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

    // The material manager owns the rim and halo, so draw them only on the
    // client-side fallback.
    let client_fx = shell.draws_client_fx();
    let rim_lines = client_fx.then(|| {
        materials::panel_rim_lines(tokens.meniscus().glass.rim, tokens.fallbacks.edge, &tokens)
    });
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
            .role(gpui::Role::Toolbar)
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
            .child(crate::theme::compositor::surface_hint(
                0.,
                crate::theme::SurfaceTag::Glass,
                tokens.preferences(),
            ))
            .when(client_fx, |bar| {
                bar.children(shell.bar_light.halo(0., &tokens))
            })
            .children(rim_lines.and_then(|(rim_dark, rim_light)| {
                rim_light.map(|light| {
                    shell
                        .bar_light
                        .clone()
                        .with_rim_reach(tokens.controls.lighting.rim_light_reach)
                        .rim(0., light, rim_dark)
                })
            }))
            .child(render_workspaces(&chips, &tokens, cx))
            .child(render_title(title, app_name, shrink_indicator, &tokens))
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
    crate::theme::compositor::overlay_layer(
        window,
        div().size_full().font(materials::ui_font(cx)).child(bar),
    )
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
fn focused_window(shell: &ShellApp) -> (Option<String>, Option<String>, Option<&'static str>) {
    let state = shell.state();
    let Some(window) = state
        .focused_window()
        .and_then(|id| state.window(id))
        .filter(|window| window.workspace() == state.active_workspace())
    else {
        return (None, None, None);
    };
    let title = truncate_title(window.title());
    let app_name = window
        .app_id()
        .map(|value| shell.app_catalog().display_name_for_class(value))
        .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(&title));
    (Some(title), app_name, window.shrink_indicator())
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
    let id = chip.id;
    let state = if chip.focused {
        ControlState::Selected
    } else {
        ControlState::Resting
    };

    let on_click = cx.listener(move |shell, _, _, cx| {
        shell.request_workspace(id);
        cx.notify();
    });
    let on_key = cx.listener(move |shell, event: &gpui::KeyDownEvent, _, cx| {
        let key = event.keystroke.key.as_str();
        if key == "enter" || key == " " || key == "space" {
            shell.request_workspace(id);
            cx.notify();
        }
    });

    let element = materials::projective_control(("workspace", id.value()), tokens, state)
        .aria_label(format!("Workspace {}", chip.label))
        .on_click(on_click)
        .when_some(chip.gaming, |chip, number| {
            chip.role(gpui::Role::Button)
                .aria_label(format!("Gaming over workspace {number}"))
                .child(
                    crate::theme::icons::sized_icon(
                        IconName::Joystick,
                        18.,
                        materials::to_rgba(tokens.colors.ink),
                    )
                    .flex_shrink_0(),
                )
        })
        .when(chip.gaming.is_none(), |element| {
            element.child(chip.label.clone())
        });
    let mut slot = div()
        .id(("workspace-slot", id.value()))
        .h(px(CHIP_HEIGHT))
        .min_w(px(CHIP_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .on_key_down(on_key);
    // A failed request marks the chip's edge in the danger tone. The OSD
    // pill carries the sentence, so the chip keeps its width.
    if chip.failed {
        slot = slot
            .rounded(px(tokens.radii.chip))
            .border_1()
            .border_color(materials::to_rgba(tokens.colors.danger));
    }
    slot.child(materials::finish_projective_control(element, tokens))
}

/// Render the focused window title.
fn render_title(
    title: Option<String>,
    app_name: Option<String>,
    shrink_indicator: Option<&'static str>,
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
            if let Some(indicator) = shrink_indicator {
                cluster = cluster.child(
                    div()
                        .text_color(secondary)
                        .text_size(px(BODY_SIZE))
                        .child(indicator),
                );
            }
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
    let open = shell.launcher_visible();
    emerge::trigger(
        "launcher-button",
        cx,
        move |shell, bounds, window, cx| {
            shell.toggle_launcher(
                emerge::OverlayAnchor::from_bar(bounds, window, cx, shell),
                cx,
            );
            cx.notify();
        },
        |click| {
            let control = materials::finish_projective_control(
                materials::projective_control(
                    "launcher-button",
                    tokens,
                    if open {
                        ControlState::Selected
                    } else {
                        ControlState::Resting
                    },
                )
                .aria_label("Apps")
                .on_click(move |event, window, cx| click(event, window, cx))
                .child(
                    crate::theme::icons::sized_icon(
                        IconName::Grid2x2,
                        18.,
                        materials::bar_inks(tokens).0,
                    )
                    .flex_shrink_0(),
                ),
                tokens,
            );
            div()
                .id("launcher-button-slot")
                .when(!open, |button| {
                    crate::ui::tooltip::attach(button, "apps", "Apps".into(), cx)
                })
                .child(control)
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
    playing: bool,
    tokens: &Tokens,
    window: &Window,
    cx: &Context<ShellApp>,
) -> Div {
    let label = label.replace(['\n', '\r'], " ");
    let viewport = div().whitespace_nowrap().overflow_hidden();
    let Some(prefix_end) = media_prefix_end(&label) else {
        return viewport.child(label);
    };
    if !playing || tokens.preferences().reduced_motion {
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
    let (_, secondary) = materials::bar_inks(tokens);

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
        let media_widget = crate::theme::widget::status("media-control", label.clone())
            .action(
                action_label,
                if playing {
                    IconName::Pause
                } else {
                    IconName::Play
                },
                on_click,
            )
            .metadata(render_media_label(label, playing, tokens, window, cx))
            .build(tokens);
        cluster = cluster.child(media_widget);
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
    executor: &gpui::BackgroundExecutor,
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
        tokens.set_compositor_blur(crate::theme::BlurCapability::Supported);

        // -- Exec & Check
        let (idle, _, _) = materials::bar_face(false, &tokens);
        let (active, edge, _) = materials::bar_face(true, &tokens);
        assert_eq!(idle.a, 0.);
        assert!(active.a > 0. && active.a < 1.);
        assert_eq!(edge.a, 0.);

        let mut preferences = tokens.preferences();
        preferences.reduced_transparency = true;
        tokens.set_preferences(preferences);
        assert_eq!(materials::bar_face(true, &tokens).0.a, 1.);

        preferences.high_contrast = true;
        tokens.set_preferences(preferences);
        assert_eq!(
            materials::bar_face(true, &tokens).1,
            materials::to_rgba(tokens.accent_ink)
        );
        assert_eq!(
            materials::bar_face(false, &tokens).1,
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
