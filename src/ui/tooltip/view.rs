//! Tooltips: one line of dark frost on a layer surface of its own.
//!
//! Meniscus owns the placement math, the dark-frost card, the disclosure
//! state and the show/hide motion. rshell owns the tooltip's layer surface,
//! its placement on the bar's output, and closing it when a panel opens.
//!
//! [`attach`] gives a control of the bar or the dock its tooltip, and
//! [`Tooltips`] holds the one tooltip the shell shows. The tooltip is a
//! layer surface, so the surface of the control it describes never clips it:
//! it opens under the bar and over the dock, centred on its control. It
//! takes no keyboard focus and no pointer input.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyWindowHandle, App, Bounds, Context, DisplayId, Div, Entity, IntoElement, Pixels, Render,
    SharedString, Size, Stateful, Subscription, Window, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, canvas, div, layer_shell, prelude::*, px, size,
};

use crate::theme::{Tokens, materials};
use crate::ui::bar;
use crate::ui::shell::{DeferredWindowRequest, PassivePointer, ShellApp, defer_window_open};
pub(in crate::ui) use meniscus_ui::tooltip::{
    Entrance, Host, TooltipAnchor, TooltipEdge as Edge, TooltipPresenter, TooltipTarget,
};

/// The layer-shell namespace of a tooltip.
pub(in crate::ui) const NAMESPACE: &str = "rshell-tooltip";

/// The tooltip the shell shows or waits to show. There is at most one.
#[derive(Default)]
pub(in crate::ui) struct Tooltips {
    presenter: TooltipPresenter,

    /// Counts every change of the target, so a dwell that ends after the
    /// pointer has left its trigger opens nothing.
    generation: u64,

    /// While the target's surface draws a frame that paints a trigger:
    /// whether it has painted the target.
    drawn: Option<bool>,
    window: Option<AnyWindowHandle>,
    request: Option<DeferredWindowRequest>,
    display_id: Option<DisplayId>,
}

/// The root view of a tooltip's surface.
struct Tooltip {
    shell: Entity<ShellApp>,
    label: SharedString,

    /// The size of the card. The surface is larger by the rise on each side.
    card: Size<Pixels>,
    surface_origin: gpui::Point<Pixels>,
    light: materials::SurfaceLight,
    pointer: Option<(Rc<PassivePointer>, Subscription)>,

    /// When the first frame was drawn, which starts the fade.
    started: Option<Instant>,

    /// The viewport and surface size of the last resize request, so a
    /// compositor that keeps another size is asked once.
    sized: Option<(Size<Pixels>, Size<Pixels>)>,
    _observe: Subscription,
}

/// A tooltip drawn by GPUI inside the surface of a frost panel.
struct Inline {
    label: SharedString,
    card: Size<Pixels>,
    tokens: Box<Tokens>,
    light: materials::SurfaceLight,
}

// region:    --- Attach

/// Give `control` a tooltip that says `label`. `id` names the control on its
/// surface.
pub(in crate::ui) fn attach<V: Host>(
    control: Stateful<Div>,
    id: impl Into<SharedString>,
    label: String,
    cx: &Context<V>,
) -> Stateful<Div> {
    meniscus_ui::tooltip::attach(control, id, label, cx)
}

/// Tell a view when the pointer is over `control`.
pub(in crate::ui) fn on_pointer<V: 'static>(
    control: Stateful<Div>,
    cx: &Context<V>,
    moved: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    left: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    meniscus_ui::tooltip::on_pointer(control, cx, moved, left)
}

/// A tooltip that says `label`, drawn by GPUI's `tooltip` inside the surface
/// of a frost panel, which is large enough to show it whole.
pub(in crate::ui) fn inline(label: String, tokens: &Tokens, cx: &mut App) -> gpui::AnyView {
    let label = SharedString::from(label);
    let card = meniscus_ui::tooltip::card_size(&label, tokens, None, cx);
    cx.new(|_| Inline {
        label,
        card,
        tokens: Box::new(tokens.clone()),
        light: materials::SurfaceLight::default(),
    })
    .into()
}

impl Host for ShellApp {
    fn edge(&self) -> Edge {
        Edge::Top {
            height: bar::BAR_HEIGHT,
        }
    }

    fn output_size(&self, window: &Window, cx: &App) -> Size<Pixels> {
        window
            .display(cx)
            .map(|display| self.logical_display_size(&*display))
            .unwrap_or_else(|| window.viewport_size())
    }

    fn schedule_tooltip(
        &mut self,
        target: TooltipTarget,
        label: String,
        anchor: TooltipAnchor,
        cx: &mut Context<Self>,
    ) {
        let display = self.bar_target.as_ref().map(|target| target.display_id);
        self.schedule_tooltip_for(display, target, label, anchor, cx);
    }

    fn leave_tooltip(&mut self, target: &TooltipTarget, cx: &mut Context<Self>) {
        self.leave_tooltip_for(target, cx);
    }

    fn press_tooltip(&mut self, target: TooltipTarget, cx: &mut Context<Self>) {
        self.press_tooltip_for(target, cx);
    }

    fn count_trigger(&mut self, target: &TooltipTarget, cx: &mut Context<Self>) {
        self.count_trigger_for(target, cx);
    }
}

// endregion: --- Attach

// region:    --- ShellApp

impl ShellApp {
    /// Whether a surface is open, or waiting to open, that a tooltip must
    /// not cover: a panel, the launcher, the overview, clipboard history, or
    /// the workspace drag pane.
    pub(super) fn tooltip_blocked(&self) -> bool {
        self.system_menu_window.is_some()
            || self.system_menu_request.is_some()
            || self.launcher_visible()
            || self.overview_visible()
            || self.overview_window_request.is_some()
            || self.clipboard_window.is_some()
            || self.clipboard_window_request.is_some()
            || self.workspace_drag.window().is_some()
    }

    /// Close the tooltip's surface, keeping the presenter's target.
    fn close_tooltip_window(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.tooltips.request.take() {
            request.cancel();
        }
        if let Some(window) = self.tooltips.window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Close the tooltip, and forget the trigger the pointer rests on.
    pub(in crate::ui) fn close_tooltip(&mut self, cx: &mut Context<Self>) {
        self.tooltips.generation = self.tooltips.generation.wrapping_add(1);
        if let Some(target) = self.tooltips.presenter.target().cloned() {
            self.tooltips.presenter.leave(&target);
        }
        self.tooltips.presenter.cancel();
        self.tooltips.drawn = None;
        self.close_tooltip_window(cx);
    }

    /// Close the tooltip of a trigger on `surface`, which is closing.
    pub(in crate::ui) fn close_tooltip_of(
        &mut self,
        surface: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        if self
            .tooltips
            .presenter
            .target()
            .is_some_and(|target| target.surface == surface)
        {
            self.close_tooltip(cx);
        }
    }

    /// A frame of `surface` painted the trigger `target`. A tooltip belongs
    /// to one control, so once a frame of its trigger's surface is over
    /// without having painted that trigger, the tooltip closes.
    pub(in crate::ui) fn count_trigger_for(
        &mut self,
        target: &TooltipTarget,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.tooltips.presenter.target() else {
            return;
        };
        if current.surface != target.surface {
            return;
        }
        let painted = current == target;
        match &mut self.tooltips.drawn {
            Some(drawn) => *drawn |= painted,
            None => {
                self.tooltips.drawn = Some(painted);
                let generation = self.tooltips.generation;
                let shell = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        if shell.tooltips.generation == generation
                            && shell.tooltips.drawn.take() == Some(false)
                        {
                            shell.close_tooltip(cx);
                        }
                    });
                });
            }
        }
    }

    /// `target` was pressed: close its tooltip, and keep it away while the
    /// pointer stays on the trigger.
    pub(in crate::ui) fn press_tooltip_for(
        &mut self,
        target: TooltipTarget,
        cx: &mut Context<Self>,
    ) {
        self.close_tooltip_window(cx);
        self.tooltips.drawn = None;
        self.tooltips.generation = self.tooltips.generation.wrapping_add(1);
        self.tooltips.presenter.press(target);
    }

    /// The pointer left `target`. Another trigger's tooltip stays.
    pub(in crate::ui) fn leave_tooltip_for(
        &mut self,
        target: &TooltipTarget,
        cx: &mut Context<Self>,
    ) {
        if self.tooltips.presenter.target() == Some(target) {
            self.close_tooltip(cx);
        }
    }

    /// The pointer came to rest on `target`: show its tooltip once the
    /// pointer has stayed for the tooltip delay.
    pub(in crate::ui) fn schedule_tooltip_for(
        &mut self,
        display_id: Option<DisplayId>,
        target: TooltipTarget,
        label: String,
        anchor: TooltipAnchor,
        cx: &mut Context<Self>,
    ) {
        if self.tooltips.presenter.target() == Some(&target) {
            return;
        }
        self.close_tooltip_window(cx);
        self.tooltips.drawn = None;
        self.tooltips.display_id = display_id;
        let delay = self.tokens.motion.tooltip_delay;
        self.tooltips
            .presenter
            .schedule(target, label, anchor, Instant::now(), delay);
        self.tooltips.generation = self.tooltips.generation.wrapping_add(1);
        let generation = self.tooltips.generation;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(delay).await;
            let _ = weak.update(cx, |shell, cx| {
                if shell.tooltips.generation != generation || shell.tooltip_blocked() {
                    return;
                }
                let due = shell
                    .tooltips
                    .presenter
                    .pending_due()
                    .unwrap_or_else(Instant::now);
                if let Some(request) = shell.tooltips.presenter.take_due(due) {
                    shell.open_tooltip(request.label.into(), request.anchor, cx);
                }
            });
        })
        .detach();
    }

    fn open_tooltip(&mut self, label: SharedString, anchor: TooltipAnchor, cx: &mut Context<Self>) {
        let rise = self.tokens.motion.tooltip.rise;
        let widest = f32::from(anchor.output.width) - 2. * rise;
        let card = meniscus_ui::tooltip::card_size(&label, &self.tokens, Some(widest), cx);
        let surface = anchor.surface(card, &self.tokens);
        // The tooltip's tint is checked against what is behind its card.
        self.backdrops
            .set_card_inset(NAMESPACE, [rise.round() as i32; 4]);
        let request = DeferredWindowRequest::default();
        self.tooltips.request = Some(request.clone());
        let display_id = self
            .tooltips
            .display_id
            .or_else(|| self.bar_target.as_ref().map(|target| target.display_id));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(surface)),
            titlebar: None,
            focus: false,
            display_id,
            window_background: WindowBackgroundAppearance::Transparent,
            kind: gpui::WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: NAMESPACE.to_owned(),
                layer: layer_shell::Layer::Overlay,
                anchor: layer_shell::Anchor::TOP | layer_shell::Anchor::LEFT,
                exclusive_zone: Some(px(-1.)),
                margin: Some((surface.origin.y, px(0.), px(0.), surface.origin.x)),
                keyboard_interactivity: layer_shell::KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let shell = cx.entity();
        defer_window_open(
            cx,
            request,
            "tooltip",
            options,
            move |window, cx| {
                // A tooltip is never a pointer target, so the pointer stays
                // over its trigger and a click reaches what is below.
                window.set_input_region(Some(&[]));
                cx.new(|cx| {
                    let pointer = PassivePointer::watch(&shell, cx);
                    Tooltip {
                        _observe: cx.observe(&shell, Tooltip::shell_changed),
                        shell,
                        label,
                        card,
                        surface_origin: surface.origin,
                        light: materials::SurfaceLight::default(),
                        pointer,
                        started: None,
                        sized: None,
                    }
                })
            },
            |shell, handle| {
                shell.tooltips.request = None;
                shell.tooltips.window = Some(handle);
            },
            |shell| shell.tooltips.request = None,
        );
    }
}

// endregion: --- ShellApp

// region:    --- Tooltip

impl Tooltip {
    /// The shell changed: leave if a surface opened that the tooltip must
    /// not cover, and draw again otherwise, since the tokens may have moved.
    fn shell_changed(&mut self, shell: Entity<ShellApp>, cx: &mut Context<Self>) {
        if shell.read(cx).tooltip_blocked() {
            cx.defer(move |cx| shell.update(cx, |shell, cx| shell.close_tooltip(cx)));
        } else {
            cx.notify();
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.read(cx);
        let tokens = shell.surface_tokens(NAMESPACE, None, window);
        let entrance = Entrance::new(&tokens);
        let now = Instant::now();
        let started = *self.started.get_or_insert(now);
        let presence = entrance.presence(now.saturating_duration_since(started));
        if presence < 1. {
            window.request_animation_frame();
        }
        let pose = entrance.pose(presence);

        let rise = px(entrance.rise);
        if let Some((source, _)) = &self.pointer {
            let bounds = Bounds::new(
                self.surface_origin + gpui::point(rise, rise + px(pose.offset)),
                self.card,
            );
            self.light
                .follow_output(bounds, source.on_output(shell, window, cx), &tokens, window);
        }
        let surface = size(self.card.width + rise * 2., self.card.height + rise * 2.);
        let viewport = window.viewport_size();
        if self.sized != Some((viewport, surface)) {
            self.sized = Some((viewport, surface));
            if surface != viewport {
                window.resize(surface);
            }
        }

        // The surface is larger than the card by the rise on each side, so
        // the compositor's blur is inset to the card. It is asked for only
        // once the card is in place, because the blur region does not move.
        if presence == 1. && viewport == surface {
            window.set_client_inset(rise);
            window.set_client_corner_radii(px(meniscus_ui::tooltip::corner_radius(&tokens)).into());
            shell.configure_surface(window, &tokens, false);
        } else {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        }

        div().size_full().overflow_hidden().child(
            div()
                .absolute()
                .left(rise)
                .top(rise + px(pose.offset))
                .w(self.card.width)
                .h(self.card.height)
                .opacity(pose.opacity)
                .child(meniscus_ui::tooltip::card(
                    self.label.clone(),
                    &tokens,
                    self.light.clone(),
                    cx,
                )),
        )
    }
}

impl Render for Inline {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let source = self.light.clone();
        let tokens = self.tokens.clone();
        div()
            .relative()
            .w(self.card.width)
            .h(self.card.height)
            .child(
                canvas(
                    move |bounds, window, _| {
                        let pointer = window.mouse_position();
                        source.follow_output(bounds, Some(pointer), &tokens, window);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(meniscus_ui::tooltip::card(
                self.label.clone(),
                &self.tokens,
                self.light.clone(),
                cx,
            ))
    }
}

// endregion: --- Tooltip

// region:    --- Tests

#[cfg(test)]
impl Tooltips {
    /// The tooltip's surface, when one is shown.
    pub(in crate::ui) fn window(&self) -> Option<AnyWindowHandle> {
        self.window
    }
}

/// What a tooltip draws, for the scenario tests.
#[cfg(test)]
pub(in crate::ui) struct Drawn {
    pub label: String,

    /// The card on the tooltip's surface.
    pub card: Bounds<Pixels>,

    /// How far under its place the card starts, and its opacity there.
    pub first_offset: f32,
    pub first_opacity: f32,
    pub duration: std::time::Duration,
}

/// Read what the tooltip in `window` draws.
#[cfg(test)]
pub(in crate::ui) fn drawn(
    window: AnyWindowHandle,
    cx: &mut gpui::TestAppContext,
) -> core::result::Result<Drawn, Box<dyn std::error::Error>> {
    let tooltip = window.downcast::<Tooltip>().ok_or("Should be a tooltip")?;
    Ok(tooltip.update(cx, |tooltip, _, cx| {
        let tokens = tooltip.shell.read(cx).tokens().clone();
        let entrance = Entrance::new(&tokens);
        let rise = px(entrance.rise);
        let first = entrance.pose(0.);
        Drawn {
            label: tooltip.label.to_string(),
            card: Bounds::new(gpui::point(rise, rise), tooltip.card),
            first_offset: first.offset,
            first_opacity: first.opacity,
            duration: entrance.duration,
        }
    })?)
}

// endregion: --- Tests
