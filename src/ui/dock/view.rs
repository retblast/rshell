//! Bottom dock for workspaces enabled by the floating-workspace toggle.
//!
//! The persistent dock is utility glass. With edge reveal it is frost,
//! because then it exists for seconds (design language 7.1).

use std::time::Instant;

use crate::theme::icons::IconName;
use gpui::{
    Bounds, Context, DisplayId, Div, Entity, IntoElement, Render, Stateful, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, div, layer_shell, prelude::*, px,
    size,
};

#[cfg(test)]
use crate::theme::MaterialType;
use crate::theme::{Card, ControlState, DockMotion, materials};
use crate::ui::emerge;
use crate::ui::shell::{DeferredWindowRequest, ShellApp, defer_window_open};
use crate::ui::tooltip::{self, Edge};
use meniscus_ui::dock::{DockIcon, DockSurface, DockTile};

/// The layer-shell namespace of the dock.
pub(in crate::ui) const NAMESPACE: &str = "rshell-dock";
const TILE_WIDTH: u32 = 44;
const DOCK_HEIGHT: f32 = 60.;
const DOCK_BOTTOM: f32 = 12.;
const EDGE_HEIGHT: f32 = 3.;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui) enum Surface {
    Dock,
    Edge,
}

#[derive(Default)]
pub(in crate::ui) struct EdgeReveal {
    revealed: bool,
    deadline: Option<Instant>,
}

impl EdgeReveal {
    fn hover(&mut self, surface: Surface, hovered: bool, now: Instant, timing: &DockMotion) {
        self.deadline = match (surface, hovered) {
            (Surface::Edge, true) => Some(now + timing.reveal_delay),
            (Surface::Dock, false) => Some(now + timing.hide_delay),
            _ => None,
        };
    }

    pub(in crate::ui) fn due(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }

    fn surface(&mut self, now: Instant, timing: &DockMotion) -> Surface {
        if self.due(now) {
            self.revealed = !self.revealed;
            self.deadline = self.revealed.then_some(now + timing.enter_timeout);
        }
        if self.revealed {
            Surface::Dock
        } else {
            Surface::Edge
        }
    }
}

impl ShellApp {
    pub(in crate::ui) fn sync_dock(&mut self, workspace_enabled: bool, cx: &mut Context<Self>) {
        let config = &self.shell_config.shell;
        let placement = if config.show_dock
            && self.availability.command_session().is_some()
            && workspace_enabled
        {
            let apps = self.dock_apps.len().min(config.dock_max_items as usize);
            let tiles = (apps + usize::from(config.show_launcher)) as u32;
            self.focused_display_id(cx)
                .filter(|_| tiles > 0)
                .map(|display| (display, 16 + tiles * TILE_WIDTH + (tiles - 1) * 6))
        } else {
            None
        };
        let Some((display, width)) = placement else {
            self.close_dock(cx);
            return;
        };
        let edge_reveal = config.dock_edge_reveal;
        if !edge_reveal
            || self
                .dock_target
                .is_some_and(|(current, _, _, _)| current != display)
        {
            self.dock_reveal = EdgeReveal::default();
        }
        let surface = if edge_reveal {
            self.dock_reveal
                .surface(Instant::now(), &self.tokens.motion.dock)
        } else {
            Surface::Dock
        };
        let target = Some((display, width, surface, edge_reveal));
        if target == self.dock_target {
            return;
        }
        self.close_dock_window(cx);
        let Some(display_bounds) = cx
            .displays()
            .into_iter()
            .find(|d| d.id() == display)
            .map(|d| d.bounds())
        else {
            return;
        };

        let request = DeferredWindowRequest::default();
        self.dock_target = target;
        self.dock_request = Some(request.clone());
        let shell = cx.entity();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                display_bounds.origin,
                size(
                    px(width as f32).min(display_bounds.size.width),
                    px(if surface == Surface::Edge {
                        EDGE_HEIGHT
                    } else {
                        DOCK_HEIGHT
                    }),
                ),
            ))),
            display_id: Some(display),
            titlebar: None,
            focus: false,
            window_background: if surface == Surface::Edge {
                WindowBackgroundAppearance::Transparent
            } else {
                materials::glass_window_background(&self.tokens)
            },
            kind: gpui::WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: if surface == Surface::Edge {
                    "rshell-dock-edge"
                } else {
                    NAMESPACE
                }
                .to_owned(),
                layer: layer_shell::Layer::Top,
                anchor: layer_shell::Anchor::BOTTOM,
                exclusive_zone: Some(px(-1.)),
                margin: Some((
                    px(0.),
                    px(0.),
                    px(if edge_reveal { 0. } else { DOCK_BOTTOM }),
                    px(0.),
                )),
                keyboard_interactivity: layer_shell::KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        defer_window_open(
            cx,
            request,
            "dock",
            options,
            move |_, cx| {
                cx.new(|cx| {
                    let subscription = cx.observe(&shell, |_, _, cx| cx.notify());
                    Dock {
                        light: materials::SurfaceLight::default(),
                        refraction: emerge::RefractionPaint::default(),
                        shell,
                        surface,
                        display_id: display,
                        edge_reveal,
                        pointer_over: false,
                        _subscription: subscription,
                    }
                })
            },
            |shell, handle| {
                shell.dock_request = None;
                shell.dock_window = Some(handle);
            },
            |shell| {
                shell.dock_request = None;
                shell.failure_history.record(
                    "Open the dock",
                    crate::Error::custom("could not open the layer surface"),
                );
            },
        );
    }

    pub(in crate::ui) fn close_dock(&mut self, cx: &mut Context<Self>) {
        self.dock_reveal = EdgeReveal::default();
        self.close_dock_window(cx);
    }

    fn close_dock_window(&mut self, cx: &mut Context<Self>) {
        self.dock_target = None;
        if let Some(request) = self.dock_request.take() {
            request.cancel();
        }
        if let Some(window) = self.dock_window.take() {
            // A tile's tooltip goes with its dock.
            self.close_tooltip_of(window, cx);
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

struct Dock {
    light: materials::SurfaceLight,
    refraction: emerge::RefractionPaint,
    shell: Entity<ShellApp>,
    surface: Surface,
    display_id: DisplayId,

    /// Whether the dock was opened to be revealed from the screen edge. It
    /// decides the surface's margin and the dock's material.
    edge_reveal: bool,

    /// Whether the pointer is on the surface: from its first motion there
    /// until it leaves.
    pointer_over: bool,
    _subscription: Subscription,
}

impl Dock {
    /// The dock's material: utility glass while it is persistent, and frost
    /// when it is revealed from the screen edge. §7.1
    #[cfg(test)]
    fn material(&self) -> MaterialType {
        if self.edge_reveal {
            MaterialType::Frost
        } else {
            MaterialType::Utility
        }
    }

    /// The distance between the dock and the bottom edge of its output.
    fn bottom(&self) -> f32 {
        if self.edge_reveal { 0. } else { DOCK_BOTTOM }
    }

    /// Tell the dock when the pointer comes onto `surface`, its root or its
    /// edge strip, and when it leaves. A surface that maps under a resting
    /// pointer hears of it too: the compositor reports the pointer entering,
    /// and GPUI passes that on as a motion.
    fn watch_pointer(surface: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        tooltip::on_pointer(
            surface,
            cx,
            |dock, window, cx| dock.set_pointer_over(true, window, cx),
            |dock, window, cx| dock.set_pointer_over(false, window, cx),
        )
    }

    /// The pointer came onto the surface or left it: start or stop the wait
    /// that reveals or hides the dock, once for each change.
    fn set_pointer_over(&mut self, over: bool, window: &Window, cx: &mut Context<Self>) {
        if self.pointer_over == over {
            return;
        }
        self.pointer_over = over;
        let surface = self.surface;
        self.shell.update(cx, |shell, _| {
            if shell.shell_config.shell.dock_edge_reveal
                && shell
                    .dock_window
                    .is_some_and(|handle| handle == window.window_handle())
            {
                let timing = shell.tokens.motion.dock;
                shell
                    .dock_reveal
                    .hover(surface, over, Instant::now(), &timing);
            }
        });
    }

    /// The dock surface as Meniscus names it.
    fn dock_surface(&self) -> DockSurface {
        if self.edge_reveal {
            DockSurface::Revealed
        } else {
            DockSurface::Persistent
        }
    }
}

impl tooltip::Host for Dock {
    fn edge(&self) -> Edge {
        Edge::Bottom {
            margin: self.bottom(),
        }
    }

    fn output_size(&self, window: &Window, cx: &gpui::App) -> gpui::Size<gpui::Pixels> {
        window
            .display(cx)
            .map(|display| self.shell.read(cx).logical_display_size(&*display))
            .unwrap_or_else(|| window.viewport_size())
    }

    fn schedule_tooltip(
        &mut self,
        target: tooltip::TooltipTarget,
        label: String,
        anchor: tooltip::TooltipAnchor,
        cx: &mut Context<Self>,
    ) {
        let display_id = self.display_id;
        self.shell.update(cx, |shell, cx| {
            shell.schedule_tooltip_for(Some(display_id), target, label, anchor, cx);
        });
    }

    fn leave_tooltip(&mut self, target: &tooltip::TooltipTarget, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            shell.leave_tooltip_for(target, cx);
        });
    }

    fn press_tooltip(&mut self, target: tooltip::TooltipTarget, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            shell.press_tooltip_for(target, cx);
        });
    }

    fn count_trigger(&mut self, target: &tooltip::TooltipTarget, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            shell.count_trigger_for(target, cx);
        });
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.surface == Surface::Edge {
            return Self::watch_pointer(div().id("dock-edge").size_full(), cx).into_any_element();
        }
        let shell = self.shell.read(cx);
        let edge_reveal = self.edge_reveal;
        let bottom = self.bottom();
        let tokens = shell.surface_tokens(NAMESPACE, None, window);
        // Glass and frost take the container radius, and the compositor's
        // blur follows it.
        let radius = tokens.radii.container;
        window.set_client_corner_radii(px(radius).into());
        shell.configure_surface(window, &tokens, true);
        let surface_tag = if edge_reveal {
            crate::theme::SurfaceTag::Frost
        } else {
            crate::theme::SurfaceTag::Glass
        };
        let (fill, ink, rim) = meniscus_ui::dock::dock_palette(self.dock_surface(), &tokens);
        let show_launcher = shell.shell_config.shell.show_launcher;
        let entries: Vec<_> = shell
            .dock_apps
            .iter()
            .take(shell.shell_config.shell.dock_max_items as usize)
            .map(|app| {
                let icon_path = app
                    .desktop_entry
                    .as_deref()
                    .and_then(|id| shell.app_catalog.get(id))
                    .and_then(|entry| entry.icon_path.clone());
                (
                    app.key.clone(),
                    app.name.clone(),
                    icon_path,
                    app.desktop_entry.clone(),
                    app.is_running(),
                )
            })
            .collect();
        // The rim takes the dock's outermost px on each side.
        let mut dock = div()
            .font_features(materials::tabular_numbers())
            .size_full()
            .px(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .overflow_hidden();
        for (key, name, path, desktop_entry, running) in entries {
            let app = self.shell.clone();
            let pin_shell = self.shell.clone();
            let tooltip = if let Some(id) = &desktop_entry {
                let pinned = shell.shell_config.shell.dock_pins.contains(id);
                format!(
                    "{name} · Right-click to {}",
                    if pinned { "unpin" } else { "pin" }
                )
            } else {
                name.clone()
            };
            let icon = match path {
                Some(path) => DockIcon::Image(path),
                None => DockIcon::Icon(IconName::AppWindow),
            };
            let key_for_click = key.clone();
            let mut tile = DockTile::new(key, name, icon)
                .tooltip(tooltip)
                .running(running)
                .on_click(move |_, _, cx| {
                    let key = key_for_click.clone();
                    app.update(cx, |shell, cx| {
                        shell.activate_dock_app(&key);
                        cx.notify();
                    });
                });
            if let Some(id) = desktop_entry {
                tile = tile.on_right_click(move |_, _, cx| {
                    pin_shell.update(cx, |shell, cx| shell.toggle_dock_pin(&id, cx));
                });
            }
            dock = dock.child(tile.render_with_tooltip(&tokens, cx));
        }
        if show_launcher {
            let app = self.shell.clone();
            let open = shell.launcher_visible();
            dock = dock.child(emerge::trigger(
                "dock-apps",
                cx,
                move |_, bounds, window, cx| {
                    let viewport = window.viewport_size();
                    let anchor = emerge::OverlayAnchor::new(bounds, window, cx, app.read(cx)).map(
                        |anchor| {
                            anchor.offset(|output| {
                                gpui::point(
                                    (output.width - viewport.width) / 2.,
                                    output.height - viewport.height - px(bottom),
                                )
                            })
                        },
                    );
                    app.update(cx, |shell, cx| shell.toggle_launcher(anchor, cx));
                },
                |click| {
                    let control = materials::finish_projective_control(
                        materials::projective_control(
                            "dock-apps",
                            &tokens,
                            if open {
                                ControlState::Selected
                            } else {
                                ControlState::Resting
                            },
                        )
                        .aria_label("Apps")
                        .on_click(move |event, window, cx| click(event, window, cx))
                        .child(
                            crate::theme::icons::icon(IconName::Grid2x2, ink)
                                .size(px(22.))
                                .flex_shrink_0(),
                        ),
                        &tokens,
                    );
                    let control = div()
                        .id("dock-apps-slot")
                        .size(px(TILE_WIDTH as f32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(control);
                    if open {
                        control
                    } else {
                        tooltip::attach(control, "dock-apps", "Apps".into(), cx)
                    }
                },
            ));
        }
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), window.viewport_size());
        // The material manager owns the rim and halo, so draw them only on the
        // client-side fallback.
        let client_fx = shell.draws_client_fx();
        let refraction = self.refraction.image(
            shell.refraction_backdrop(NAMESPACE, &tokens),
            Card {
                left: 0.,
                top: 0.,
                width: bounds.size.width.into(),
                height: bounds.size.height.into(),
                radius,
                pointer: None,
            },
            bounds.size,
            &tokens,
            window,
            cx,
        );
        let dock = self
            .light
            .track(dock.id("dock-light-input"), bounds, &tokens);
        let sea_glass = (!tokens.uses_solid_fallbacks() && !tokens.preferences().high_contrast)
            .then_some(tokens.sea_glass);
        let body = div()
            .relative()
            .size_full()
            .when(client_fx, |body| {
                body.children(self.light.halo(radius, &tokens))
            })
            .child(dock);
        let surface = if client_fx {
            materials::rimmed(
                fill,
                radius,
                rim,
                self.light
                    .clone()
                    .with_rim_reach(tokens.controls.lighting.rim_light_reach),
                (rim.1.is_some() && fill.a < 1.)
                    .then_some(tokens.meniscus().droplet.rim_light.width),
                sea_glass,
                refraction,
                body,
            )
            .into_any_element()
        } else {
            body.bg(fill).rounded(px(radius)).into_any_element()
        };
        crate::theme::compositor::overlay_layer(
            window,
            div()
                .id("dock")
                .size_full()
                .when(edge_reveal, |dock| Self::watch_pointer(dock, cx))
                .child(crate::theme::compositor::surface_hint(
                    radius,
                    surface_tag,
                    tokens.preferences(),
                ))
                .child(surface),
        )
        .into_any_element()
    }
}

// region:    --- Tests

/// What the dock in `window` is drawn with, for the scenario tests: its
/// material, its fill, and the ink of its symbols.
#[cfg(test)]
pub(in crate::ui) fn drawn(
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::TestAppContext,
) -> core::result::Result<(MaterialType, gpui::Rgba, gpui::Rgba), Box<dyn std::error::Error>> {
    let dock = window.downcast::<Dock>().ok_or("Should be the dock")?;
    Ok(dock.update(cx, |dock, _, cx| {
        let tokens = dock.shell.read(cx).tokens().clone();
        let (fill, ink, _) = meniscus_ui::dock::dock_palette(dock.dock_surface(), &tokens);
        (dock.material(), fill, ink)
    })?)
}

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use crate::theme::Tokens;

    #[test]
    fn test_ui_dock_hover_requires_edge_dwell_and_hides_after_leave() -> Result<()> {
        // -- Setup & Fixtures
        let now = Instant::now();
        let mut reveal = EdgeReveal::default();
        let timing = Tokens::default().motion.dock;

        // -- Exec & Check
        reveal.hover(Surface::Edge, true, now, &timing);
        assert_eq!(reveal.surface(now, &timing), Surface::Edge);
        reveal.hover(Surface::Edge, false, now, &timing);
        assert_eq!(
            reveal.surface(now + timing.reveal_delay, &timing),
            Surface::Edge
        );
        reveal.hover(Surface::Edge, true, now, &timing);
        let shown = now + timing.reveal_delay;
        assert_eq!(reveal.surface(shown, &timing), Surface::Dock);
        reveal.hover(Surface::Dock, true, shown, &timing);
        let left = shown + timing.enter_timeout;
        assert_eq!(reveal.surface(left, &timing), Surface::Dock);
        reveal.hover(Surface::Dock, false, left, &timing);
        assert_eq!(
            reveal.surface(left + timing.hide_delay, &timing),
            Surface::Edge
        );

        Ok(())
    }

    #[test]
    fn test_ui_dock_surface_remaps_to_edge_when_pointer_misses_dock() -> Result<()> {
        // -- Setup & Fixtures
        let now = Instant::now();
        let mut reveal = EdgeReveal::default();
        let timing = Tokens::default().motion.dock;

        // -- Exec
        reveal.hover(Surface::Edge, true, now, &timing);

        // -- Check
        let shown = now + timing.reveal_delay;
        assert_eq!(reveal.surface(shown, &timing), Surface::Dock);
        assert_eq!(
            reveal.surface(shown + timing.enter_timeout, &timing),
            Surface::Edge
        );

        Ok(())
    }
}

// endregion: --- Tests
