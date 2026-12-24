//! rshell's layer-surface host for Meniscus frost panels.
//!
//! Meniscus owns panel placement, the card-and-nub shape, the emerge outline,
//! the blur and refraction effects, and painting. rshell owns the layer
//! surface, the compositor blur worker and the popup lifecycle.

use gpui::{
    AnimationExt, AnyElement, AnyWindowHandle, Bounds, ClickEvent, Context, DisplayId, Div, Edges,
    IntoElement, Pixels, Point, Render, Size, Stateful, Window, WindowBounds, WindowKind,
    WindowOptions, div, layer_shell::Anchor, point, prelude::*, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use crate::services::display_socket::DisplaySocket;
use crate::services::popup_blur::{Mask as BlurMask, Placement as BlurPlacement, PopupBlur};
use crate::theme::panel::{
    self, OverlayAnchor as PanelAnchor, PanelRenderer, PanelRequest, PopoverPlacement,
    RefractionBackdrop, shadow_room as panel_shadow_room,
};
use crate::theme::{Card, CubicBezier, Tokens, materials};

pub(in crate::ui) use crate::theme::panel::RefractionPaint;

/// How long an emerge takes, from the motion tokens and the reduced-motion
/// preference.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Timing {
    open: Duration,
    close: Duration,
    close_ease: CubicBezier,

    /// The crossfade that replaces the emerge under reduced motion.
    reduced: Option<Duration>,
}

impl Timing {
    pub(in crate::ui) fn new(tokens: &Tokens) -> Self {
        let motion = tokens.motion;
        Self {
            open: motion.popover.open,
            close: motion.popover.close,
            close_ease: motion.ease_in_out,
            reduced: tokens
                .preferences()
                .reduced_motion
                .then_some(motion.reduced),
        }
    }
}

/// The container of a frost panel's content, with frost's font and ink.
/// [`Emerge::panel`] draws the frost itself behind it.
pub(in crate::ui) fn frost_surface(tokens: &Tokens, cx: &gpui::App) -> Div {
    let (_, ink, _) = materials::frost_palette(tokens);
    div()
        .size_full()
        .font(materials::ui_font(cx))
        .text_color(ink)
        .text_size(px(13.))
}

/// Where a panel's blur surface goes: the display its worker connects to,
/// and the output on it. A shell without a display socket, such as a shell
/// built for a test, has nothing to blur.
fn blur_output(
    display: &dyn gpui::PlatformDisplay,
    socket: Option<&DisplaySocket>,
) -> Option<(DisplaySocket, uuid::Uuid)> {
    socket.cloned().zip(display.uuid().ok())
}

/// A click handler that runs `activate` with the trigger's laid-out bounds.
pub(in crate::ui) type TriggerClick =
    Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static>;

/// Wrap a control that opens an overlay from a control.
///
/// `build` receives the click handler to give the control. The wrapper
/// records the control's laid-out bounds, which the handler passes to
/// `activate`. Meniscus controls already carry their press physics.
pub(in crate::ui) fn trigger<V: 'static, E: IntoElement>(
    id: &str,
    cx: &Context<V>,
    activate: impl Fn(&mut V, Bounds<Pixels>, &mut Window, &mut Context<V>) + 'static,
    build: impl FnOnce(TriggerClick) -> E,
) -> AnyElement {
    let bounds = Rc::new(Cell::new(None));
    let click_bounds = bounds.clone();
    let click: TriggerClick = Box::new(cx.listener(move |view, _: &ClickEvent, window, cx| {
        if let Some(bounds) = click_bounds.get() {
            activate(view, bounds, window, cx);
        }
    }));
    let control = build(click);
    div()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| bounds.set(children.first().copied()))
        .child(control)
        .id(format!("emerge-trigger-{id}"))
        .debug_selector({
            let id = id.to_owned();
            move || id.clone()
        })
        .into_any_element()
}

/// Use the laid-out control bounds for mouse and keyboard activation.
pub(in crate::ui) fn trigger_stateful<V: 'static>(
    id: &str,
    control: Stateful<Div>,
    tokens: &Tokens,
    cx: &Context<V>,
    activate: impl Fn(&mut V, Bounds<Pixels>, &mut Window, &mut Context<V>) + 'static,
) -> AnyElement {
    materials::finish_projective_control(
        trigger_with(control, cx, activate, |control| control).id(format!("emerge-trigger-{id}")),
        tokens,
    )
    .into_any_element()
}

pub(in crate::ui) fn bar_trigger(
    id: &'static str,
    control: Stateful<Div>,
    open: bool,
    tokens: &Tokens,
    cx: &Context<crate::ui::shell::ShellApp>,
    activate: impl Fn(
        &mut crate::ui::shell::ShellApp,
        Bounds<Pixels>,
        &mut Window,
        &mut Context<crate::ui::shell::ShellApp>,
    ) + 'static,
) -> AnyElement {
    let (fill, edge, _) = materials::bar_face(true, tokens);
    let (rest_fill, rest_edge, _) = materials::bar_face(false, tokens);
    let reduced = tokens.preferences().reduced_motion;
    let spring = tokens.motion.popover.trigger_spring;
    let colors = move |control: Stateful<Div>, progress: f32| {
        let progress = progress.clamp(0.0, 1.0);
        control
            .bg(materials::blend_toward(rest_fill, fill, progress))
            .border_color(materials::blend_toward(rest_edge, edge, progress))
    };
    let target = if open { 1.0 } else { 0.0 };
    let trigger = trigger_with(control, cx, activate, move |control| {
        if reduced {
            colors(control, target).into_any_element()
        } else {
            control
                .with_spring(
                    id,
                    gpui::SpringAnimation::new(gpui::SpringConfig::new(
                        spring.stiffness(),
                        spring.damping_coefficient(),
                        1.0,
                    ))
                    .to(target)
                    .from(0.0),
                    colors,
                )
                .into_any_element()
        }
    })
    .id(format!("bar-trigger-{id}"));
    materials::finish_projective_control(trigger, tokens).into_any_element()
}

fn trigger_with<V: 'static, E: IntoElement>(
    control: Stateful<Div>,
    cx: &Context<V>,
    activate: impl Fn(&mut V, Bounds<Pixels>, &mut Window, &mut Context<V>) + 'static,
    decorate: impl FnOnce(Stateful<Div>) -> E,
) -> Div {
    let bounds = Rc::new(Cell::new(None));
    let click_bounds = bounds.clone();
    div()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| bounds.set(children.first().copied()))
        .child(decorate(control.on_click(cx.listener(
            move |view, _: &ClickEvent, window, cx| {
                if let Some(bounds) = click_bounds.get() {
                    activate(view, bounds, window, cx);
                }
            },
        ))))
}

/// Trigger bounds in logical pixels relative to a specific output.
pub(in crate::ui) struct OverlayAnchor {
    button: Bounds<Pixels>,
    display_id: DisplayId,
    output: Size<Pixels>,
    blur_output: Option<(DisplaySocket, uuid::Uuid)>,
}

impl OverlayAnchor {
    pub fn from_bar(
        button: Bounds<Pixels>,
        window: &Window,
        app: &gpui::App,
        shell: &crate::ui::shell::ShellApp,
    ) -> Option<Self> {
        let mut anchor = Self::new(button, window, app, shell)?;
        anchor.output.width = window.viewport_size().width;
        Some(anchor)
    }

    pub fn new(
        button: Bounds<Pixels>,
        window: &Window,
        app: &gpui::App,
        shell: &crate::ui::shell::ShellApp,
    ) -> Option<Self> {
        let display = window.display(app)?;
        let output = shell.logical_display_size(&*display);
        Some(Self {
            button,
            display_id: display.id(),
            output,
            blur_output: blur_output(&*display, shell.display_socket.as_ref()),
        })
    }

    pub fn offset(mut self, offset: impl FnOnce(Size<Pixels>) -> Point<Pixels>) -> Self {
        self.button.origin += offset(self.output);
        self
    }

    pub(in crate::ui) fn place(self, options: &mut WindowOptions, tokens: &Tokens) -> Emerge {
        let Some(bounds) = options.window_bounds else {
            return Emerge::new(None);
        };
        let desired = bounds.get_bounds().size;
        let popover =
            PanelAnchor::new(self.button, self.output).place(desired, panel_shadow_room(tokens));
        options.display_id = Some(self.display_id);
        place_options(options, &popover);
        let mut motion = Emerge::from_placement(&popover);
        motion.blur_origin = self
            .blur_output
            .map(|(display, output)| (display, output, popover.surface.origin));
        motion
    }
}

/// Place a popover's layer surface on its output.
fn place_options(options: &mut WindowOptions, placement: &PopoverPlacement) {
    options.window_bounds = Some(WindowBounds::Windowed(placement.surface));
    let WindowKind::LayerShell(layer) = &mut options.kind else {
        return;
    };
    layer.anchor = Anchor::TOP | Anchor::LEFT;
    layer.exclusive_zone = Some(px(-1.));
    layer.margin = Some((
        placement.surface.origin.y,
        px(0.),
        px(0.),
        placement.surface.origin.x,
    ));
    options.window_background = gpui::WindowBackgroundAppearance::Transparent;
}

struct PanelBlur {
    worker: PopupBlur,
    current: RefCell<BlurMask>,
}

impl PanelBlur {
    fn update(&self, mask: BlurMask) {
        if *self.current.borrow() != mask {
            self.current.replace(mask.clone());
            self.worker.set_mask(mask);
        }
    }
}

pub(in crate::ui) trait EmergeView: Render {
    fn motion(&mut self) -> &mut Emerge;
}

/// Redirect an existing overlay without losing the trigger used to open it.
pub(in crate::ui) fn retract<V: EmergeView + 'static>(
    window: Option<AnyWindowHandle>,
    toggle: bool,
    timing: Timing,
    cx: &mut gpui::App,
) -> bool {
    window
        .and_then(|window| window.downcast::<V>())
        .is_some_and(|window| {
            window
                .update(cx, |view, _, cx| {
                    if toggle {
                        view.motion().toggle_retraction(timing);
                    } else {
                        view.motion().retract(timing);
                    }
                    cx.notify();
                })
                .is_ok()
        })
}

use gpui::{PathBuilder, canvas};

pub(in crate::ui) struct Emerge {
    /// The control's centre on the edge the panel grows from, relative to
    /// the card's left edge.
    origin: Option<Point<Pixels>>,

    /// The gutter between the control's edge and the card.
    top_inset: Pixels,
    opens_up: bool,

    /// The space around the card on its surface: the room for its shadow,
    /// and the gutter on the control's side.
    margin: Edges<Pixels>,
    started: Rc<Cell<Option<Instant>>>,
    armed: bool,
    from: f32,
    target: f32,
    close_ready: Rc<Cell<bool>>,
    region: Option<(Size<Pixels>, Bounds<Pixels>)>,
    pressed_outside: Rc<Cell<bool>>,
    size_limit: Option<Size<Pixels>>,

    /// The display and the output the blur surface goes on, and where the
    /// panel's surface sits on that output.
    blur_origin: Option<(DisplaySocket, uuid::Uuid, Point<Pixels>)>,
    blur: Option<(BlurPlacement, Rc<PanelBlur>)>,
    renderer: PanelRenderer,
    hide_pointer: bool,
    last_shape: Option<Card>,
}

impl Emerge {
    pub fn new(origin: Option<Point<Pixels>>) -> Self {
        Self {
            origin,
            top_inset: px(0.),
            opens_up: false,
            margin: Edges::default(),
            started: Rc::default(),
            armed: false,
            from: 0.,
            target: 1.,
            close_ready: Rc::default(),
            region: None,
            pressed_outside: Rc::default(),
            size_limit: None,
            blur_origin: None,
            blur: None,
            renderer: PanelRenderer::new(),
            hide_pointer: false,
            last_shape: None,
        }
    }

    fn from_placement(placement: &PopoverPlacement) -> Self {
        let margin = placement.margin();
        Self {
            top_inset: placement.top_inset,
            opens_up: placement.opens_up,
            margin: Edges {
                top: px(margin.top),
                right: px(margin.right),
                bottom: px(margin.bottom),
                left: px(margin.left),
            },
            size_limit: Some(placement.surface.size),
            ..Self::new(Some(placement.origin))
        }
    }

    pub fn settled() -> Self {
        Self {
            from: 1.,
            ..Self::new(None)
        }
    }

    /// A panel in the middle of its output, at the size `options` asks for.
    pub fn centered(
        options: &mut WindowOptions,
        display: &dyn gpui::PlatformDisplay,
        display_socket: Option<&DisplaySocket>,
        output: Size<Pixels>,
        tokens: &Tokens,
    ) -> Self {
        let Some(bounds) = options.window_bounds else {
            return Self::settled();
        };
        let desired = bounds.get_bounds().size;
        let gap = panel::GAP;
        let panel = size(
            desired.width.min((output.width - gap * 2.).max(px(1.))),
            desired.height.min((output.height - gap * 2.).max(px(1.))),
        );
        let top_left = point(
            (output.width - panel.width) / 2.,
            (output.height - panel.height) / 2.,
        );
        Self::placed(
            options,
            display,
            display_socket,
            output,
            Bounds::new(top_left, panel),
            tokens,
        )
    }

    /// A panel whose card is at `card` on its output, on a layer surface
    /// that also has room for the card's shadow.
    pub fn placed(
        options: &mut WindowOptions,
        display: &dyn gpui::PlatformDisplay,
        display_socket: Option<&DisplaySocket>,
        output: Size<Pixels>,
        card: Bounds<Pixels>,
        tokens: &Tokens,
    ) -> Self {
        let placement = PopoverPlacement::unanchored(card, output, panel_shadow_room(tokens));
        place_options(options, &placement);
        let mut motion = Self {
            origin: None,
            from: 1.,
            ..Self::from_placement(&placement)
        };
        motion.blur_origin = blur_output(display, display_socket)
            .map(|(display, output)| (display, output, placement.surface.origin));
        motion
    }

    /// Grow into place from the panel's top edge instead of showing settled.
    pub(in crate::ui) fn with_opening(mut self) -> Self {
        self.from = 0.;
        self
    }

    pub(in crate::ui) fn without_blur(mut self) -> Self {
        self.blur_origin = None;
        self
    }

    /// The space around the card on its surface.
    pub fn margin(&self) -> Edges<Pixels> {
        self.margin
    }

    /// The region of the surface that takes input, once a frame has set it.
    #[cfg(test)]
    pub fn input_region(&self) -> Option<Bounds<Pixels>> {
        self.region.map(|(_, region)| region)
    }

    pub fn anchored(&self) -> bool {
        self.top_inset > px(0.)
    }

    /// Whether the panel is retracting or has retracted.
    #[cfg(test)]
    pub fn retracting(&self) -> bool {
        self.target == 0.
    }

    /// A point of the surface, from the card's corner.
    pub fn local_origin(&self, point: Point<Pixels>) -> Point<Pixels> {
        point - gpui::point(self.margin.left, self.margin.top)
    }

    pub fn retract(&mut self, timing: Timing) {
        self.redirect(0., timing, Instant::now());
    }

    pub fn toggle_retraction(&mut self, timing: Timing) {
        self.redirect(1. - self.target, timing, Instant::now());
    }

    fn redirect(&mut self, target: f32, timing: Timing, now: Instant) {
        if self.target == target {
            return;
        }
        self.from = self.progress(now, timing);
        self.target = target;
        self.started.set(Some(now));
        self.close_ready.set(false);
    }

    fn progress(&self, now: Instant, timing: Timing) -> f32 {
        let Some(start) = self.started.get() else {
            return self.from;
        };
        let distance = (self.target - self.from).abs();
        let full = match timing.reduced {
            Some(crossfade) => crossfade,
            None if self.target > 0. => timing.open,
            None => timing.close,
        };
        let duration = full.mul_f32(distance).max(Duration::from_millis(1));
        let u = (now.duration_since(start).as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.);
        let u = if self.target == 0. && timing.reduced.is_none() {
            timing.close_ease.ease(u)
        } else {
            u
        };
        if u == 1. {
            self.target
        } else {
            self.from + (self.target - self.from) * u
        }
    }

    pub fn take_finished_retraction(&mut self, timing: Timing) -> bool {
        if self.target == 0.
            && !self.close_ready.get()
            && self.progress(Instant::now(), timing) == 0.
        {
            self.close_ready.set(true);
            true
        } else {
            false
        }
    }

    pub fn finish_popup<V: 'static>(
        &mut self,
        shell: &gpui::Entity<crate::ui::shell::ShellApp>,
        window: &Window,
        tokens: &Tokens,
        cx: &mut Context<V>,
    ) {
        let handle = window.window_handle();
        if self.take_finished_retraction(Timing::new(tokens)) {
            let shell = shell.clone();
            let close_ready = self.close_ready.clone();
            cx.spawn(async move |_, cx| {
                if close_ready.get() {
                    shell.update(cx, |shell, cx| shell.dismiss_popup(handle, cx));
                }
            })
            .detach();
        }
        if self.pressed_outside.take() {
            let shell = shell.clone();
            cx.defer(move |cx| shell.update(cx, |shell, cx| shell.retract_popup(handle, cx)));
        }
    }

    /// Draw the panel on its surface through the Meniscus panel renderer.
    pub fn panel<V: 'static>(
        &mut self,
        window: &mut Window,
        tokens: &Tokens,
        shell: &gpui::Entity<crate::ui::shell::ShellApp>,
        content: impl IntoElement,
        backdrop: Option<RefractionBackdrop>,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let material_manager = shell.read(cx).uses_material_manager();
        let backdrop = backdrop.filter(|_| !material_manager);
        let viewport = window.viewport_size();
        let surface = self.panel_size(viewport);
        let card = self.card(surface);
        let progress = self.frame(window, Timing::new(tokens));
        let anchor = self.origin.filter(|_| self.anchored()).map(|origin| {
            Bounds::new(
                point(card.left() + origin.x, card.top()),
                size(px(0.), px(0.)),
            )
        });
        let request = PanelRequest {
            card,
            anchor,
            output: surface,
            surface: Some(Bounds::new(Point::default(), surface)),
            progress,
            reduced_motion: tokens.preferences().reduced_motion,
            opens_up: self.opens_up,
            top_inset: self.top_inset,
            backdrop,
        };
        let mut visuals = panel::resolve_panel(&request, tokens);
        if self.hide_pointer {
            let plain = Card {
                pointer: None,
                ..visuals.shape
            };
            let outline = plain
                .outline()
                .into_iter()
                .map(|[x, y]| point(px(x), px(y)))
                .collect::<Vec<_>>();
            let nub_outline = plain
                .outline()
                .into_iter()
                .map(|[x, y]| {
                    [
                        x + f32::from(visuals.surface.left()),
                        y + f32::from(visuals.surface.top()),
                    ]
                })
                .collect();
            visuals.shape = plain;
            visuals.outline = outline;
            visuals.regions.nub_outline = nub_outline;
            visuals.regions.blur = visuals.card;
        }
        self.last_shape = Some(visuals.shape);
        let regions = visuals.regions.clone();
        if self.size_limit.is_some() && self.region != Some((viewport, regions.input)) {
            self.region = Some((viewport, regions.input));
            if surface != viewport {
                window.resize(surface);
            }
            window.set_input_region(Some(&[regions.input]));
        }
        if material_manager {
            self.blur = None;
            shell.read(cx).configure_surface(window, tokens, false);
        } else if self.size_limit.is_some() {
            let mask = if let Some(blob) = &visuals.emerge_outline {
                BlurMask::Outline(blob.clone())
            } else if progress > 0. {
                BlurMask::Outline(visuals.outline.clone())
            } else {
                BlurMask::Empty
            };
            self.sync_blur(surface, tokens);
            if let Some((_, blur)) = &self.blur {
                blur.update(mask);
            }
        } else if self.armed {
            if progress == 1. {
                materials::set_frost_backdrop(window, tokens);
            } else {
                window.set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
            }
        }
        let pressed_outside = self.pressed_outside.clone();
        let rendered = self.renderer.render(&visuals, tokens, window, content, cx);
        div()
            .w(surface.width)
            .h(surface.height)
            .overflow_hidden()
            .on_any_mouse_down(move |_, window, _| {
                pressed_outside.set(true);
                window.refresh();
            })
            .child(rendered)
            .into_any_element()
    }

    /// The card on a surface of `surface` px.
    fn card(&self, surface: Size<Pixels>) -> Bounds<Pixels> {
        let Edges {
            top,
            right,
            bottom,
            left,
        } = self.margin;
        Bounds::new(
            point(left, top),
            size(
                (surface.width - left - right).max(px(0.)),
                (surface.height - top - bottom).max(px(0.)),
            ),
        )
    }

    /// Keep the bar anchor for motion and placement but draw a continuous edge.
    pub(in crate::ui) fn without_pointer(mut self) -> Self {
        self.hide_pointer = true;
        self
    }

    /// The panel's shape, as resolved in its last frame.
    #[cfg(test)]
    pub(in crate::ui) fn shape(&self, _card: Bounds<Pixels>, _tokens: &Tokens) -> Card {
        self.last_shape.unwrap_or(Card {
            left: 0.,
            top: 0.,
            width: 0.,
            height: 0.,
            radius: 0.,
            pointer: None,
        })
    }

    fn sync_blur(&mut self, size: Size<Pixels>, tokens: &Tokens) {
        let Some((display, output, origin)) = self.blur_origin.as_ref().filter(|_| {
            matches!(
                materials::glass_window_background(tokens),
                gpui::WindowBackgroundAppearance::Blurred
            )
        }) else {
            self.blur = None;
            return;
        };
        let placement = BlurPlacement {
            output: *output,
            x: f32::from(origin.x) as i32,
            y: f32::from(origin.y) as i32,
            width: f32::from(size.width) as i32,
            height: f32::from(size.height) as i32,
        };
        if placement.width <= 0 || placement.height <= 0 {
            return;
        }
        if self
            .blur
            .as_ref()
            .is_none_or(|(current, _)| *current != placement)
        {
            self.blur = PopupBlur::start(display.clone(), placement)
                .ok()
                .map(|worker| {
                    (
                        placement,
                        Rc::new(PanelBlur {
                            worker,
                            current: RefCell::new(BlurMask::Empty),
                        }),
                    )
                });
        }
    }

    pub fn page(
        &mut self,
        window: &mut Window,
        tokens: &Tokens,
        size: Size<Pixels>,
        content: impl IntoElement,
    ) -> Div {
        let progress = self.frame(window, Timing::new(tokens));
        let outline = panel::frame_outline(
            size,
            tokens,
            progress,
            self.top_inset,
            self.opens_up,
            self.origin,
        );
        let popover = tokens.motion.popover;
        let mut tint = panel::geometry::panel_tint(tokens);
        tint.a *= f32::from(popover.page_blob_opacity.percent()) / 100. * (1. - progress);
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .children(outline.map(|outline| Self::paint_outline(outline, tint)))
            .child(
                div()
                    .size_full()
                    .opacity(panel::page_opacity(
                        progress,
                        popover.page_fade_end,
                        tokens.preferences().reduced_motion,
                    ))
                    .child(content),
            )
    }

    fn panel_size(&self, viewport: Size<Pixels>) -> Size<Pixels> {
        self.size_limit.map_or(viewport, |limit| {
            size(
                viewport.width.min(limit.width),
                viewport.height.min(limit.height),
            )
        })
    }

    /// The size of the card on a surface the compositor configured as
    /// `viewport`.
    pub fn content_size(&self, viewport: Size<Pixels>) -> Size<Pixels> {
        self.card(self.panel_size(viewport)).size
    }

    fn frame(&mut self, window: &mut Window, timing: Timing) -> f32 {
        if !self.armed && self.from != self.target {
            self.armed = true;
            let started = self.started.clone();
            window.on_next_frame(move |window, _| {
                if started.get().is_none() {
                    started.set(Some(Instant::now()));
                }
                window.refresh();
            });
        }
        let progress = self.progress(Instant::now(), timing);
        if progress != self.target {
            window.request_animation_frame();
        }
        progress
    }

    fn paint_outline(outline: Vec<Point<Pixels>>, fill: gpui::Rgba) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut path = PathBuilder::fill();
                if let Some((first, rest)) = outline.split_first() {
                    path.move_to(bounds.origin + *first);
                    for vertex in rest {
                        path.line_to(bounds.origin + *vertex);
                    }
                    path.close();
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, fill);
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    fn test_ui_emerge_redirect_keeps_current_progress_when_reversed() -> Result<()> {
        // -- Setup & Fixtures
        let mut motion = Emerge::new(None);
        let timing = Timing::new(&Tokens::default());
        let start = Instant::now();
        motion.started.set(Some(start));

        // -- Exec & Check
        let close_at = start + Duration::from_millis(100);
        let opening = motion.progress(close_at, timing);
        motion.redirect(0., timing, close_at);
        assert_eq!(motion.progress(close_at, timing), opening);
        let reopen_at = close_at + Duration::from_millis(20);
        let closing = motion.progress(reopen_at, timing);
        motion.redirect(1., timing, reopen_at);
        assert_eq!(motion.progress(reopen_at, timing), closing);

        Ok(())
    }
}

// endregion: --- Tests
