//! Meniscus control shapes: the shape of a control says what it does.
//!
//! Section 3 of the design language gives each kind of control a shape, and
//! sections 5.1 and 8 give each state a signal of its own, so that on,
//! chosen, selected, and focused never look alike:
//!
//! | Meaning | Signal | Built by |
//! |---|---|---|
//! | on or off | a pill track with an accent fill and a droplet knob | [`toggle`], [`switch`] |
//! | one of a few | a group with one sliding highlight | [`segmented`], [`segment`] |
//! | selected row or tab | the hug, with a bold accent-ink label | [`ghost`] or `materials::control` in [`ControlState::Selected`] |
//! | keyboard focus | a ring that stands off the control: one on a rounded rectangle, two on a droplet, and a ring at the edge of a text input with an accent border | [`focus_ring`], [`droplet_focus`], [`field`] |
//! | a tool on frost | no fill until hover | [`ghost`] |
//!
//! A failure is not a control state. It is danger ink with an icon, drawn by
//! the surface that reports it.
//!
//! The colours are resolved by pure functions ([`ghost_style`],
//! [`segment_style`], [`switch_style`]) so they are tested without a display.
//! Every control here is a tab stop that Enter or Space activates, shows the
//! focus ring, and exposes its role and state to assistive technology.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Background, BorderStyle, Bounds, BoxShadow, ClickEvent,
    Corners, DispatchPhase, Div, DragMoveEvent, Element, ElementId, FontWeight, Global,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, Role, ScrollHandle, SharedString, Stateful,
    Toggled, WeakFocusHandle, Window, canvas, div, linear_color_stop, linear_gradient, point,
    prelude::*, px, quad, relative, size, transparent_black,
};

use crate::theme::color::Opacity;
use crate::theme::materials::{
    SurfaceLight, THUMB_REST, ThumbLight, bar_edge, blend_toward, light_angle, lit_edge,
    paint_soft_light, radius, resolve_style, to_rgba,
};
use crate::theme::meniscus::{
    DropletFocus, FocusRing, InputFocus, Segmented, ShadowLayer, Slider, Toggle,
};
use crate::theme::motion::Motion;
use crate::theme::tokens::FocusToken;
use crate::theme::{Color, ControlState, CubicBezier, MaterialType, Tokens};

/// The width of the edge every control keeps, drawn or not, so a control
/// does not move when a state gives it a border.
const EDGE: f32 = 1.;

/// A control's label size, 14 px. §5.2
const LABEL: f32 = 14.;

/// The mark a keyboard-focused control leaves in the text style its children
/// inherit: a text background nothing can see.
///
/// GPUI 0.3.11 has no outline, and `focus_visible` refines only the focused
/// element, with no group form as `group_hover` is for hover. A box shadow
/// cannot leave the gap, because it is filled. The text style is the one
/// thing a focused element's refinement hands down to its children, so the
/// ring, a child, reads this mark there.
const FOCUS_MARK: Hsla = Hsla {
    h: 0.6,
    s: 1.,
    l: 0.5,
    a: 0.,
};

/// The shape that decides how a control draws keyboard focus. §4.2, §8
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusShape {
    /// A rounded rectangle: one ring that stands off it.
    Rectangle,

    /// A droplet: two rings, the outer one softer.
    Droplet,

    /// A text input: a ring at its edge, around an accent border.
    Input,
}

/// One ring of keyboard focus, resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    /// The ring's width in px.
    pub width: f32,

    /// The gap between the control's edge and the ring in px.
    pub gap: f32,

    /// The ring's colour: the accent at the ring's opacity.
    pub color: Rgba,
}

/// One ring as it is painted: a quad with a border and no fill.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RingQuad {
    bounds: Bounds<Pixels>,

    /// The corner radius, which fits in `bounds`.
    radius: Pixels,
    width: Pixels,
    color: Rgba,
}

/// What brings the control with keyboard focus into view.
///
/// GPUI moves focus without scrolling, and a control knows neither the
/// container that scrolls it nor its own focus handle. So a scrolling
/// container names itself here while it paints ([`reveal_focus`]), and the
/// rings of the focused control, which paint inside it, move its contents.
#[derive(Default)]
struct Reveal {
    /// The scrolling container whose contents are being painted, and its
    /// window.
    container: Option<(AnyWindowHandle, ScrollHandle)>,

    /// The focus that was last brought into view. A control is revealed
    /// once, when the keyboard reaches it, so the page scrolls freely after.
    revealed: Option<WeakFocusHandle>,
}

impl Global for Reveal {}

/// A toggle's resolved look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchStyle {
    /// The track's fill: the accent when on.
    pub track: Rgba,

    /// The track's edge, drawn only under high contrast.
    pub edge: Rgba,

    /// The knob's fill.
    pub knob: Rgba,

    /// The knob's edge.
    pub knob_edge: Rgba,

    /// The knob's diameter in px.
    pub knob_size: f32,

    /// The knob's distance from the track's left edge in px.
    pub knob_offset: f32,
}

// region:    --- Styles

/// Pure resolution of a ghost control's colours for a state. Returns
/// (background, optional border, text).
///
/// A ghost control sits on frost and has no fill until hover, so its text is
/// frost's and glass is never stacked on glass (section 7.1, panels with
/// fields). Its hovered and pressed fills are utility glass's. Selected, it
/// draws the hug. Keyboard focus changes no colour: it is the ring.
pub fn ghost_style(state: ControlState, tokens: &Tokens) -> (Rgba, Option<Rgba>, Rgba) {
    let edge = tokens
        .preferences()
        .high_contrast
        .then(|| to_rgba(tokens.fallbacks.edge));
    let ink = tokens.frost.text;
    let clear = to_rgba(Color::new(0, 0, 0, 0));
    match state {
        ControlState::Selected => resolve_style(state, MaterialType::Frost, tokens),
        ControlState::Resting | ControlState::Focused => (clear, edge, to_rgba(ink)),
        ControlState::Hovered | ControlState::Pressed => (
            to_rgba(state.fill(tokens.utility.background, tokens.accent)),
            edge,
            to_rgba(ink),
        ),
        // Section 5.1 keeps the lightest ink for disabled text.
        ControlState::Disabled => (clear, edge, to_rgba(tokens.colors.ink_3)),
    }
}

/// Pure resolution of a segment's colours. Returns (background, optional
/// border, text).
///
/// The chosen segment has a pale face and bold ink. The others are ghosts.
pub fn segment_style(chosen: bool, tokens: &Tokens) -> (Rgba, Option<Rgba>, Rgba) {
    match (chosen, tokens.preferences().high_contrast) {
        (true, true) => resolve_style(ControlState::Resting, MaterialType::Droplet, tokens),
        (true, false) => {
            let colors = tokens.controls.segmented;
            (to_rgba(colors.chosen), None, to_rgba(colors.ink))
        }
        (false, _) => {
            let (fill, _, ink) = ghost_style(ControlState::Resting, tokens);
            (fill, None, ink)
        }
    }
}

/// Pure resolution of the rings keyboard focus draws around a control of
/// `shape`, the innermost first.
///
/// A rounded rectangle draws one ring (section 8), a droplet two (section
/// 4.2), and a text input one with no gap, which goes with an accent border
/// (section 8).
pub fn focus_rings(shape: FocusShape, tokens: &Tokens) -> Vec<Ring> {
    let resolve = |token: FocusRing| Ring {
        width: token.width,
        gap: token.gap,
        color: to_rgba(tokens.focus.color.with_opacity(token.opacity)),
    };
    match shape {
        FocusShape::Rectangle => {
            let FocusToken {
                ring, width, gap, ..
            } = tokens.focus;
            vec![Ring {
                width,
                gap,
                color: to_rgba(ring),
            }]
        }
        FocusShape::Droplet => {
            let DropletFocus { ring, halo } = tokens.meniscus().droplet.focus;
            vec![resolve(ring), resolve(halo)]
        }
        FocusShape::Input => {
            let InputFocus { width, opacity } = tokens.controls.input_focus;
            vec![resolve(FocusRing {
                width,
                gap: 0.,
                opacity,
            })]
        }
    }
}

/// The room keyboard focus needs around a control of `shape` in px: the
/// reach of its outermost ring, and one pixel for that ring's soft edge.
///
/// A ring is drawn outside its control and takes no room in the layout. A
/// container that clips its contents, such as a scrolling list, keeps this
/// much padding around its controls so the ring of one at its edge shows
/// whole.
pub fn focus_room(shape: FocusShape, tokens: &Tokens) -> f32 {
    reach(&focus_rings(shape, tokens)) + 1.
}

/// Move the edge at which `container` clips its contents outward by the
/// [`focus_room`] of `shape`, without moving the contents: a negative margin
/// that the same padding fills.
///
/// It is for a container whose controls reach its edge, such as a scrolling
/// list of rows, where the rings would be cut. The container needs that much
/// free space around it, such as its panel's padding or the gap to its
/// neighbours, and a size that comes from its flex container, not a fixed
/// one.
pub fn ring_room<E: Styled>(container: E, shape: FocusShape, tokens: &Tokens) -> E {
    let room = px(focus_room(shape, tokens));
    container.m(-room).p(room)
}

/// Each page owns its wheel destination. Keyboard reveal and precise input
/// use the underlying GPUI handle directly.
#[derive(Default)]
pub struct PageScroll {
    handle: ScrollHandle,
    wheel: Rc<WheelState>,
}

impl std::ops::Deref for PageScroll {
    type Target = ScrollHandle;

    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

#[derive(Default)]
struct WheelState {
    motion: Cell<Option<WheelMotion>>,
    scheduled: Cell<bool>,
}

#[derive(Clone, Copy)]
struct WheelMotion {
    start: Pixels,
    last: Pixels,
    target: Pixels,
    started: Instant,
    duration: Duration,
    curve: CubicBezier,
}

impl WheelMotion {
    fn destination(
        current: Pixels,
        pending: Option<Pixels>,
        delta: Pixels,
        limit: Pixels,
    ) -> Pixels {
        // A reversal must respond immediately, even during a long fling.
        let base = pending
            .filter(|goal| (*goal > current) == (delta > px(0.)))
            .unwrap_or(current);
        (base + delta).clamp(-limit, px(0.))
    }

    fn tick(
        wheel: Weak<WheelState>,
        handle: ScrollHandle,
        owner: gpui_kit::EntityId,
        window: &Window,
    ) {
        window.on_next_frame(move |window, cx| {
            let Some(state) = wheel.upgrade() else { return };
            state.scheduled.set(false);
            let Some(mut motion) = state.motion.take() else {
                return;
            };
            let offset = handle.offset();
            if offset.y != motion.last {
                return;
            }
            let progress = motion.started.elapsed().as_secs_f32() / motion.duration.as_secs_f32();
            let target = motion.target.clamp(-handle.max_offset().y, px(0.));
            motion.last = if progress >= 1. {
                target
            } else {
                motion.start + (target - motion.start) * motion.curve.ease(progress)
            };
            handle.set_offset(point(offset.x, motion.last));
            cx.notify(owner);
            if motion.last != target {
                state.motion.set(Some(motion));
                state.scheduled.set(true);
                Self::tick(wheel, handle, owner, window);
            }
        });
    }
}

impl PageScroll {
    #[cfg(test)]
    pub fn is_animating(&self) -> bool {
        self.wheel.motion.get().is_some()
    }

    pub fn for_list(list: &gpui_kit::UniformListScrollHandle) -> Self {
        Self {
            handle: list.0.borrow().base_handle.clone(),
            ..Self::default()
        }
    }

    pub fn cancel(&self) {
        self.wheel.motion.set(None);
    }

    // GPUI applies its delta before the page's bubble listener. Snapshot
    // before dispatch so child controls that consume a wheel event keep it.
    pub fn animate(&self, container: Stateful<Div>, tokens: &Tokens) -> Stateful<Div> {
        let duration = tokens.motion.durations.small;
        if tokens.preferences().reduced_motion || duration.is_zero() {
            self.cancel();
            return container;
        }
        let curve = tokens.motion.ease_out;
        let snapshot = Rc::new(Cell::new(None));
        let capture = snapshot.clone();
        let before = self.handle.clone();
        let handle = self.handle.clone();
        let wheel = self.wheel.clone();
        container
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let owner = window.current_view();
                        let before = before.clone();
                        let capture = capture.clone();
                        window.on_mouse_event(move |_: &gpui_kit::ScrollEvent, phase, _, _| {
                            if phase == DispatchPhase::Capture {
                                capture.set(Some((before.offset().y, owner)));
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .on_scroll(move |event, window, _| {
                let Some((start, owner)) = snapshot.take() else {
                    return;
                };
                let offset = handle.offset();
                let delta = offset.y - start;
                if event.delta.precise() || event.source == gpui_kit::ScrollSource::Touch {
                    wheel.motion.set(None);
                    return;
                }
                if delta == px(0.) {
                    return;
                }
                let previous = wheel.motion.get();
                let pending = previous
                    .filter(|old| old.last == start)
                    .map(|old| old.target);
                let target = WheelMotion::destination(start, pending, delta, handle.max_offset().y);
                handle.set_offset(point(offset.x, start));
                if target == start {
                    wheel.motion.set(None);
                    return;
                }
                wheel.motion.set(Some(WheelMotion {
                    start,
                    last: start,
                    target,
                    started: Instant::now(),
                    duration,
                    curve,
                }));
                if !wheel.scheduled.replace(true) {
                    WheelMotion::tick(Rc::downgrade(&wheel), handle.clone(), owner, window);
                }
            })
    }
}

/// Reveal keyboard focus immediately and ease discrete wheel events.
pub fn reveal_focus(
    container: Stateful<Div>,
    scroll: &PageScroll,
    tokens: &Tokens,
) -> Stateful<Div> {
    let handle = scroll.handle.clone();
    scroll
        .animate(container.track_scroll(scroll), tokens)
        .child(
            canvas(
                |_, _, _| (),
                move |_, (), window, cx| {
                    cx.default_global::<Reveal>().container =
                        Some((window.window_handle(), handle.clone()));
                },
            )
            .absolute()
            .size_0(),
        )
}

/// Pure resolution of a toggle's track and knob.
pub fn switch_style(on: bool, tokens: &Tokens) -> SwitchStyle {
    let Toggle {
        width,
        height,
        inset,
        off,
    } = tokens.controls.toggle;
    let preferences = tokens.preferences();
    let droplet = tokens.meniscus().droplet;
    let knob_size = height - inset * 2.;
    // The knob is droplet-like: the top of the droplet's white body, so a
    // trace of the track shows through it. It is solid when transparency
    // is not wanted.
    let knob = if preferences.reduced_transparency || preferences.high_contrast {
        Color::white()
    } else {
        Color::white().with_opacity(droplet.gradient.top)
    };
    SwitchStyle {
        track: to_rgba(if on { tokens.accent } else { off }),
        edge: to_rgba(if preferences.high_contrast {
            tokens.fallbacks.edge
        } else {
            Color::new(0, 0, 0, 0)
        }),
        knob: to_rgba(knob),
        knob_edge: to_rgba(droplet.rim_light.hairline),
        knob_size,
        knob_offset: if on { width - inset - knob_size } else { inset },
    }
}

/// The tone of a droplet: the colour that tints its glass. §4.2
///
/// A neutral droplet has no tone, so its shine is white. A tinted droplet's
/// shine is the tone lightened toward white, never plain white: a white
/// blob on coloured glass reads as grime, while a coloured shine reads as
/// light coming through the glass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tone {
    /// No tint: the glass is white.
    Neutral,

    /// The accent in use.
    Accent,

    /// The danger ink.
    Danger,
}

impl Tone {
    /// The tone's ink: the colour its label is drawn in. §4.2
    pub fn ink(self, tokens: &Tokens) -> Color {
        match self {
            Self::Neutral => tokens.colors.ink,
            Self::Accent => tokens.accent_ink,
            Self::Danger => tokens.colors.danger,
        }
    }

    /// The tone's colour: the accent in use or the danger ink. The neutral
    /// tone has none.
    fn tint(self, tokens: &Tokens) -> Option<Color> {
        match self {
            Self::Neutral => None,
            Self::Accent => Some(tokens.accent),
            Self::Danger => Some(tokens.colors.danger),
        }
    }

    /// The tone's wash over the droplet's body, at rest or on hover.
    ///
    /// The accent takes the droplet's own wash, and the danger ink the
    /// lighter one, because a wash strong enough for the accent would dull
    /// the red (section 4.1).
    fn wash(self, tokens: &Tokens, hovered: bool) -> Option<(Color, Opacity)> {
        let droplet = tokens.meniscus().droplet;
        let tint = self.tint(tokens)?;
        let wash = match self {
            Self::Accent => droplet.wash,
            Self::Danger => droplet.tone_wash,
            Self::Neutral => return None,
        };
        let percent = if hovered {
            (f32::from(wash.percent()) * droplet.hover_wash_scale).min(100.) as u8
        } else {
            wash.percent()
        };
        Some((tint, Opacity::from_percent(percent)))
    }
}

/// A droplet's resolved look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropletStyle {
    /// The body's gradient: its top and its bottom.
    pub body_top: Rgba,

    pub body_bottom: Rgba,

    /// The sheen over the body's top half.
    pub sheen: Rgba,

    /// The glint's spot.
    pub glint: Rgba,

    /// Where the glint sits, as a share of the droplet's width and height.
    pub glint_x: f32,

    pub glint_y: f32,

    /// The rim light along the droplet's edge.

    /// The label's ink.
    pub ink: Rgba,
}

/// Pure resolution of a droplet's colours for a tone and a state.
///
/// The body, the sheen, the glint, and the rim come from the droplet's
/// tokens. The tone is a wash over the body, in the accent's own strength for
/// the accent and the lighter one for the danger ink, and the hover raises
/// both the body and the wash.
pub fn droplet_style(tone: Tone, state: ControlState, tokens: &Tokens) -> DropletStyle {
    let droplet = tokens.meniscus().droplet;
    let hovered = state == ControlState::Hovered;
    let gradient = match tone {
        Tone::Neutral if hovered => droplet.hover_gradient,
        Tone::Neutral => droplet.gradient,
        Tone::Accent | Tone::Danger if hovered => droplet.tinted_hover_gradient,
        Tone::Accent | Tone::Danger => droplet.tinted_gradient,
    };
    let washed = |base: Color| match tone.wash(tokens, hovered) {
        Some((tint, opacity)) => tint.with_opacity(opacity).over(base),
        None => base,
    };
    // A tinted droplet's shine is its tone lightened toward white, never
    // plain white: a white spot on coloured glass reads as grime.
    let (sheen, glint) = match tone.tint(tokens) {
        Some(tint) => {
            let shine = tint.mix(Color::white(), 0.55);
            (shine, shine)
        }
        None => (Color::white(), Color::white()),
    };
    DropletStyle {
        body_top: to_rgba(washed(Color::white().with_opacity(gradient.top))),
        body_bottom: to_rgba(washed(Color::white().with_opacity(gradient.bottom))),
        sheen: to_rgba(sheen.with_opacity(if hovered {
            droplet.sheen.hover
        } else {
            droplet.sheen.opacity
        })),
        glint: to_rgba(glint.with_opacity(droplet.glint.opacity)),
        glint_x: droplet.glint.x,
        glint_y: droplet.glint.y,
        ink: to_rgba(tone.ink(tokens)),
    }
}

// endregion: --- Styles

// region:    --- Elements

/// Give `control` the keyboard focus ring of a rounded rectangle: a ring in
/// the accent that stands off the control by a gap (section 8), shown only
/// while the control has keyboard focus.
///
/// `control` must be focusable and keep a 1 px edge, and `radius` is its
/// corner radius. The ring is drawn outside the control and takes no room in
/// the layout, so a container that clips its contents needs [`focus_room`]
/// of padding around a control at its edge.
pub fn focus_ring(control: Stateful<Div>, radius: f32, tokens: &Tokens) -> Stateful<Div> {
    keyboard_focus(control, FocusShape::Rectangle, radius, tokens)
}

/// Give `control`, a droplet, its keyboard focus: a ring that stands off it
/// and a softer ring outside that one (section 4.2).
///
/// It asks of `control` what [`focus_ring`] asks.
pub fn droplet_focus(control: Stateful<Div>, radius: f32, tokens: &Tokens) -> Stateful<Div> {
    keyboard_focus(control, FocusShape::Droplet, radius, tokens)
}

/// A text input's paper field. `focused` says whether the input inside it
/// has the keyboard, and then the field draws an accent border and the
/// input's ring, which starts at the field's edge (sections 7 and 8).
///
/// The caller adds the input, without an appearance of its own, as a child.
pub fn field(id: ElementId, focused: bool, tokens: &Tokens) -> Stateful<Div> {
    let radius = tokens.radii.field;
    let paper = tokens.meniscus().paper;
    let high_contrast = tokens.preferences().high_contrast;
    let mut inset = shadow_layer(paper.field_inset);
    inset.inset = true;
    let field = div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .rounded(px(radius))
        .bg(to_rgba(if high_contrast {
            tokens.paper.background
        } else {
            paper.field_fill
        }))
        .text_color(to_rgba(tokens.paper.text))
        .border_1()
        .border_color(transparent_black());
    block_panel_press(
        field
            .when(!high_contrast, |field| field.shadow(vec![inset]))
            .child(field_focus(focused, radius, tokens)),
    )
}

fn field_focus(focused: bool, radius: f32, tokens: &Tokens) -> impl IntoElement + use<> {
    let rings = focus_rings(FocusShape::Input, tokens);
    let reach = reach(&rings) + EDGE;
    let outset = px(-reach);
    let target = if focused { 1. } else { 0. };
    let high_contrast = tokens.preferences().high_contrast;
    let duration = if high_contrast {
        Duration::ZERO
    } else if tokens.preferences().reduced_motion {
        tokens.motion.reduced
    } else {
        tokens.motion.durations.small
    };
    let ease = tokens.motion.ease_out;
    let edge = to_rgba(if high_contrast {
        tokens.fallbacks.edge
    } else {
        tokens.meniscus().paper.field_edge
    });
    let accent = to_rgba(tokens.focus.color);
    canvas(
        move |_, window, _| {
            window.with_global_id("field-focus".into(), |id, window| {
                window.with_element_state(id, |state: Option<HoverFade>, window| {
                    let now = Instant::now();
                    let mut fade = state.unwrap_or_else(|| HoverFade::new(target, target, now));
                    if fade.target != target {
                        fade = HoverFade::new(fade.eased(now, duration, ease), target, now);
                    }
                    let amount = fade.eased(now, duration, ease);
                    if amount != target {
                        window.request_animation_frame();
                    }
                    (amount, fade)
                })
            })
        },
        move |bounds, amount, window, cx| {
            let field = Bounds::new(
                bounds.origin + point(px(reach - EDGE), px(reach - EDGE)),
                size(
                    bounds.size.width - px((reach - EDGE) * 2.),
                    bounds.size.height - px((reach - EDGE) * 2.),
                ),
            );
            window.paint_quad(quad(
                field,
                Corners::all(px(radius)),
                transparent_black(),
                px(EDGE),
                blend_toward(edge, accent, amount),
                BorderStyle::default(),
            ));
            if focused {
                reveal(bounds, window, cx);
            }
            if amount > 0. {
                for ring in ring_quads(bounds, radius, &rings) {
                    window.paint_quad(quad(
                        ring.bounds,
                        Corners::all(ring.radius),
                        transparent_black(),
                        ring.width,
                        Rgba {
                            a: ring.color.a * amount,
                            ..ring.color
                        },
                        BorderStyle::default(),
                    ));
                }
            }
        },
    )
    .absolute()
    .top(outset)
    .bottom(outset)
    .left(outset)
    .right(outset)
}

/// A ghost control: a tool or secondary action on frost, with no fill until
/// hover. In [`ControlState::Selected`] it is a selected row or tab and
/// draws the hug.
///
/// The caller adds the label, the click handler, and, for a row or tab, its
/// role and `aria_selected`.
#[cfg(test)]
pub fn ghost(id: impl Into<SharedString>, tokens: &Tokens, state: ControlState) -> Stateful<Div> {
    let id = id.into();
    let selected = state == ControlState::Selected;
    // The hug takes the chip radius (section 6.3, study 5).
    let radius = if selected {
        tokens.radii.chip
    } else {
        tokens.radii.button
    };
    let control = div()
        .id(ElementId::from(id.clone()))
        .debug_selector(move || id.to_string())
        .min_h(px(tokens.controls.target))
        .px_2()
        .flex()
        .items_center()
        .flex_shrink_0()
        .text_size(px(LABEL));
    let control = ghost_face(control, radius, tokens, state);
    if state == ControlState::Disabled {
        control
    } else {
        focus_ring(control.focusable().tab_index(0), radius, tokens)
    }
}

/// Build a ghost control whose complete composed subtree will be projected by
/// [`projective_press`]. The caller adds content before applying the wrapper.
pub(crate) fn projective_ghost(
    id: impl Into<SharedString>,
    tokens: &Tokens,
    state: ControlState,
) -> Stateful<Div> {
    let id = id.into();
    let selected = state == ControlState::Selected;
    let radius = if selected {
        tokens.radii.chip
    } else {
        tokens.radii.button
    };
    let control = div()
        .id(ElementId::from(id.clone()))
        .debug_selector(move || id.to_string())
        .min_h(px(tokens.controls.target))
        .px_2()
        .flex()
        .items_center()
        .flex_shrink_0()
        .text_size(px(LABEL));
    let control = ghost_face_projective(control, radius, tokens, state);
    if state == ControlState::Disabled {
        control
    } else {
        focus_ring(control.focusable().tab_index(0), radius, tokens)
    }
}

/// Give a row with its own layout and focus handling the shared ghost face.
/// Add the visible contents after the face.
#[cfg(test)]
pub(crate) fn ghost_face(
    control: Stateful<Div>,
    radius: f32,
    tokens: &Tokens,
    state: ControlState,
) -> Stateful<Div> {
    let (fill, edge, ink) = ghost_style(state, tokens);
    let selected = state == ControlState::Selected;
    let control = control
        .rounded(px(radius))
        .text_color(ink)
        .border_1()
        .border_color(edge.unwrap_or(fill))
        .when(selected, |control| control.font_weight(FontWeight::BOLD));
    match state {
        ControlState::Disabled => control,
        ControlState::Selected => control_face(control, radius, tokens, [fill; 3]),
        _ => {
            let (hovered, _, _) = ghost_style(ControlState::Hovered, tokens);
            let (pressed, _, _) = ghost_style(ControlState::Pressed, tokens);
            control_face(control, radius, tokens, [fill, hovered, pressed])
        }
    }
}

/// Give a composed projective control its ghost material without a second
/// pressure tracker.
pub(crate) fn ghost_face_projective(
    control: Stateful<Div>,
    radius: f32,
    tokens: &Tokens,
    state: ControlState,
) -> Stateful<Div> {
    let (fill, edge, ink) = ghost_style(state, tokens);
    let selected = state == ControlState::Selected;
    let control = control
        .rounded(px(radius))
        .text_color(ink)
        .border_1()
        .border_color(edge.unwrap_or(fill))
        .when(selected, |control| control.font_weight(FontWeight::BOLD));
    match state {
        ControlState::Disabled => control,
        ControlState::Selected => fade_hover(
            control,
            radius,
            tokens,
            Some(fill),
            None,
            false,
            move |_| fill,
        ),
        _ => {
            let (hovered, _, _) = ghost_style(ControlState::Hovered, tokens);
            let (pressed, _, _) = ghost_style(ControlState::Pressed, tokens);
            fade_hover(
                control,
                radius,
                tokens,
                Some(pressed),
                None,
                false,
                move |amount| blend_toward(fill, hovered, amount),
            )
        }
    }
}

/// A toggle's pill track and droplet knob, for a control that flips a state.
///
/// It is the picture only. [`toggle`] is the whole control, and a control of
/// another material that flips a state adds this as its last child and
/// exposes `Role::Switch` with `aria_toggled`.
pub fn switch(on: bool, tokens: &Tokens) -> Div {
    let Toggle { width, height, .. } = tokens.controls.toggle;
    let SwitchStyle {
        track,
        edge,
        knob,
        knob_edge,
        knob_size,
        knob_offset,
    } = switch_style(on, tokens);
    let knob = div()
        .id("switch-knob")
        .relative()
        .size(px(knob_size))
        .ml(px(knob_offset - EDGE))
        .rounded(px(knob_size / 2.))
        .bg(knob)
        .border_1()
        .border_color(knob_edge)
        .shadow(contact_shadow(tokens));
    let style = droplet_style(Tone::Neutral, ControlState::Resting, tokens);
    div()
        .flex_shrink_0()
        .w(px(width))
        .h(px(height))
        .rounded(px(height / 2.))
        .relative()
        .bg(track)
        .children(on.then(|| level_fill(1., tokens)))
        .border_1()
        .border_color(edge)
        .flex()
        .items_center()
        .child(droplet_glint(knob, style, tokens, None))
}

/// A toggle built for [`projective_press`], with its label and switch as one
/// composed Meniscus surface.
pub(crate) fn projective_toggle(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    tokens: &Tokens,
) -> Stateful<Div> {
    let label = label.into();
    projective_ghost(id, tokens, ControlState::Resting)
        .w_full()
        .gap_2()
        .role(Role::Switch)
        .aria_label(label.clone())
        .aria_toggled(toggled(on))
        .child(press_content(
            div().flex_1().min_w(px(0.)).truncate().child(label),
            tokens,
        ))
        .child(press_content(switch(on, tokens), tokens))
}

/// The assistive-technology state of something that is on or off, or chosen
/// or not.
pub fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

/// The group of a segmented control, which picks one of a few. The caller
/// adds one [`segment`] for each choice.
pub fn segmented(id: impl Into<ElementId>, tokens: &Tokens) -> SegmentedGroup<'_> {
    let Segmented { padding, track, .. } = tokens.controls.segmented;
    let edge = if tokens.preferences().high_contrast {
        tokens.fallbacks.edge
    } else {
        tokens.hairline
    };
    let selected = Rc::new(Cell::new(None));
    let group = div()
        .id(id)
        .role(Role::RadioGroup)
        .relative()
        .self_start()
        .grid()
        .flex_shrink_0()
        .gap(px(padding * 0.5))
        .p(px(padding))
        .rounded(px(tokens.radii.group))
        .bg(to_rgba(track))
        .when(tokens.preferences().high_contrast, |group| {
            group.border_1().border_color(to_rgba(edge))
        })
        .child(selection_slide(selected.clone(), tokens));
    SegmentedGroup {
        group,
        selected,
        choices: 0,
        tokens,
    }
}

/// A group keeps one shared highlight behind the choices and tracks the
/// chosen bounds through layout. Call `finish` after adding the choices.
pub struct SegmentedGroup<'a> {
    group: Stateful<Div>,
    selected: Rc<Cell<Option<Bounds<Pixels>>>>,
    choices: u16,
    tokens: &'a Tokens,
}

impl SegmentedGroup<'_> {
    pub fn with_choice(
        mut self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        chosen: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let selected = self.selected.clone();
        let button = segment(id, label, chosen, self.tokens)
            .when(chosen, |button| {
                button.child(
                    canvas(
                        move |bounds, _, _| selected.set(Some(bounds)),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .on_click(on_click);
        self.group = self.group.child(button);
        self.choices += 1;
        self
    }

    pub fn finish(self) -> Stateful<Div> {
        self.group.grid_cols(self.choices.max(1))
    }
}

/// One choice of a [`segmented`] control. The caller adds its click handler.
fn segment(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    chosen: bool,
    tokens: &Tokens,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let (fill, edge, ink) = segment_style(chosen, tokens);
    let (hovered, _, _) = ghost_style(ControlState::Hovered, tokens);
    let (pressed, _, _) = ghost_style(ControlState::Pressed, tokens);
    let padding = tokens.controls.segmented.padding;
    let radius = tokens.radii.concentric(tokens.radii.group, padding);
    let control = div()
        .id(ElementId::from(id.clone()))
        .debug_selector(move || id.to_string())
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_toggled(toggled(chosen))
        .h(px(tokens.controls.target))
        .flex()
        .flex_shrink_0()
        .focusable()
        .tab_index(0);
    let face = div()
        .id("projective-segment-face")
        .h_full()
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .text_color(ink)
        .text_size(px(LABEL))
        .font_weight(FontWeight::SEMIBOLD)
        .border_1()
        .border_color(if chosen && !tokens.preferences().high_contrast {
            transparent_black().into()
        } else {
            edge.unwrap_or(fill)
        });
    let clear = transparent_black().into();
    let hovered = if chosen { clear } else { hovered };
    let pressed = if chosen { clear } else { pressed };
    let pressure = Pressure::projective(tokens);
    let face = fade_hover(
        face,
        radius,
        tokens,
        Some(pressed),
        None,
        false,
        move |amount| blend_toward(clear, hovered, amount),
    )
    .child(pressure.layer(radius, tokens))
    .child(label);
    let effect = pressure.projection(tokens, px(1.));
    focus_ring(
        pressure
            .track(control)
            .child(projected_content(face, effect)),
        radius,
        tokens,
    )
}

/// A droplet button: the shape a button takes in Meniscus. §4
///
/// The caller adds the click handler, the role, and the label. The droplet's
/// body is an absolute child, so the label and press shading can sit above it.
pub fn droplet_button(
    id: impl Into<SharedString>,
    content: impl IntoElement,
    tone: Tone,
    tokens: &Tokens,
) -> Stateful<Div> {
    let id = id.into();
    let resting = droplet_style(tone, ControlState::Resting, tokens);
    let hovered = droplet_style(tone, ControlState::Hovered, tokens);
    let body = droplet_body(id.clone(), resting, hovered, tokens);
    let control = div()
        .id(ElementId::from(id.clone()))
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .relative()
        .flex()
        .items_stretch()
        .min_h(px(tokens.controls.target))
        .focusable()
        .tab_index(0);
    let radius = radius(MaterialType::Droplet, tokens);
    let pressure = Pressure::projective(tokens);
    let face = div()
        .id("projective-droplet-face")
        .relative()
        .flex()
        .w_full()
        .items_center()
        .justify_center()
        .rounded_full()
        .shadow(droplet_shadow(tokens))
        .active(|style| style.shadow(droplet_pressed_shadow(tokens)))
        .child(body)
        .child(pressure.layer(radius, tokens))
        .child(
            div()
                .px(px(tokens.spacing.scale[5]))
                .text_color(resting.ink)
                .text_size(px(LABEL))
                .font_weight(FontWeight::SEMIBOLD)
                .child(content),
        );
    let shadow = tokens.meniscus().droplet.shadow.key;
    let padding = px(2. * shadow.sigma + shadow.y.abs()).max(px(1.));
    let effect = pressure.projection(tokens, padding);
    let control = pressure
        .track(control)
        .child(projected_content(face, effect));
    droplet_focus(control, radius, tokens)
}

/// Keep the icon and label together on the projected face.
pub(crate) fn droplet_button_with_icon(
    id: impl Into<SharedString>,
    label: &'static str,
    icon: gpui_kit::assets::IconName,
    tone: Tone,
    tokens: &Tokens,
) -> Stateful<Div> {
    let ink = droplet_style(tone, ControlState::Resting, tokens).ink;
    let content = div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            gpui_kit::svg()
                .path(icon.path())
                .size(px(LABEL))
                .text_color(ink),
        )
        .child(label);
    droplet_button(id, content, tone, tokens).aria_label(label)
}

/// A slider: a pill track and a droplet thumb. §3, §7
///
/// `value` is the value from 0 to 100, or `None` when the control cannot be
/// read. The caller adds the change handler, which receives the new value.
///
/// The thumb is the control the keyboard reaches, so the focus rings are the
/// droplet's two rings around it. The track takes the pointer: a click sets
/// the value, and a drag keeps setting it.
pub fn slider(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    value: Option<u8>,
    on_change: impl Fn(u8, &mut Window, &mut App) + 'static,
    tokens: &Tokens,
) -> Stateful<Div> {
    ranged_slider(id, label, value, 0..=100, on_change, tokens)
}

/// The shared level control with an integer range other than percentages.
pub(crate) fn ranged_slider(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    value: Option<u8>,
    range: std::ops::RangeInclusive<u8>,
    on_change: impl Fn(u8, &mut Window, &mut App) + 'static,
    tokens: &Tokens,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let Slider {
        track,
        thumb: thumb_size,
        ..
    } = tokens.controls.slider;
    let (min, max) = (*range.start(), *range.end());
    let span = max.saturating_sub(min);
    let value = value.map(|value| value.max(min).min(max));
    let fraction = value.map(|value| f32::from(value - min) / f32::from(span.max(1)));
    let on_change = Rc::new(on_change);
    let pressure = Pressure::projective(tokens);
    // The track's bounds, so a press on the slider can be read as a value.
    let seen: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let painted = seen.clone();
    let track_bounds = canvas(
        move |canvas_bounds, _, _| painted.set(Some(canvas_bounds)),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();

    let change = on_change.clone();
    let clicked = seen.clone();
    let on_down = move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
        let Some(bounds) = clicked.get() else {
            return;
        };
        change(min + level_at(bounds, event.position, span), window, cx);
    };

    let change = on_change.clone();
    let dragged = seen.clone();
    let drag = SliderDrag(id.clone());
    let drag_id = id.clone();
    let on_drag = move |event: &DragMoveEvent<SliderDrag>, window: &mut Window, cx: &mut App| {
        if event.drag(cx).0 != drag_id {
            return;
        }
        // The value comes from the track, not the row: the row is wider by a
        // thumb on each side, so its ends would not reach 0 or 100.
        let Some(bounds) = dragged.get() else {
            return;
        };
        change(
            min + level_at(bounds, event.event.position, span),
            window,
            cx,
        );
    };

    let change = on_change.clone();
    let on_key = move |key: &str, window: &mut Window, cx: &mut App| {
        let Some(value) = value else {
            return;
        };
        let next = match key {
            "left" | "down" => value.saturating_sub(1).max(min),
            "right" | "up" => value.saturating_add(1).min(max),
            "home" => min,
            "end" => max,
            _ => return,
        };
        if next != value {
            change(next, window, cx);
        }
    };

    let style = droplet_style(Tone::Neutral, ControlState::Resting, tokens);
    let thumb = div()
        .id(ElementId::from(format!("{id}-thumb")))
        .accessibility_id(id.clone())
        .role(Role::Slider)
        .aria_label(label)
        .aria_orientation(gpui_kit::Orientation::Horizontal)
        .aria_numeric_value_step(1.)
        .aria_min_numeric_value(f64::from(min))
        .aria_max_numeric_value(f64::from(max))
        .when_some(value, |thumb, value| {
            thumb.aria_numeric_value(f64::from(value))
        })
        .when(value.is_none(), |thumb| {
            thumb.aria_description("Unavailable")
        })
        .absolute()
        .left(relative(fraction.unwrap_or(0.)))
        .top(px(track / 2. - thumb_size / 2.))
        .ml(px(-thumb_size / 2.))
        .size(px(thumb_size))
        .rounded_full();
    let face = div()
        .id("projective-thumb-face")
        .absolute()
        .inset_0()
        .child(pressure.thumb(thumb_size, style, tokens));
    let light = ThumbLight::default();
    let face = face.when(value.is_some(), |face| {
        droplet_glint(face, style, tokens, Some((&pressure, light.clone())))
    });
    let margin = [
        tokens.meniscus().droplet.shadow.contact,
        tokens.controls.slider.pressed_thumb_shadow,
    ]
    .into_iter()
    .map(shadow_reach)
    .fold(px(1.), Pixels::max);
    let thumb = thumb.child(projected_content(face, pressure.projection(tokens, margin)));

    let thumb = thumb.when(value.is_some(), |thumb| {
        let increase = on_key.clone();
        let decrease = on_key.clone();
        thumb
            .focusable()
            .tab_index(0)
            .on_key_down(move |event, window, cx| on_key(&event.keystroke.key, window, cx))
            .on_a11y_action(
                gpui_kit::AccessibleAction::Increment,
                move |_, window, cx| {
                    increase("right", window, cx);
                },
            )
            .on_a11y_action(
                gpui_kit::AccessibleAction::Decrement,
                move |_, window, cx| {
                    decrease("left", window, cx);
                },
            )
            .on_a11y_action(
                gpui_kit::AccessibleAction::SetValue,
                move |data, window, cx| {
                    if let Some(accesskit::ActionData::NumericValue(requested)) = data
                        && requested.is_finite()
                    {
                        let next = requested.round().clamp(f64::from(min), f64::from(max)) as u8;
                        if value != Some(next) {
                            on_change(next, window, cx);
                        }
                    }
                },
            )
    });
    let thumb = droplet_focus(thumb, radius(MaterialType::Droplet, tokens), tokens);

    let track = level_body(fraction, tokens)
        .id("slider-track")
        .child(track_bounds)
        .child(thumb);

    // The pointer takes the whole slider, not only its track: a press on the
    // thumb or beside it sets the value, and a drag keeps setting it.
    div()
        .id(ElementId::from(id.clone()))
        .debug_selector(move || id.to_string())
        .relative()
        .w_full()
        .h(px(tokens.controls.target))
        .px(px(thumb_size / 2.))
        .flex()
        .items_center()
        .when(value.is_some(), |slider| {
            pressure
                .track(light.track(slider, tokens))
                .on_mouse_down(MouseButton::Left, on_down)
                .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .on_drag_move(on_drag)
        })
        .child(track)
}

// endregion: --- Elements

// region:    --- Support

#[derive(Clone, Copy)]
pub(super) struct HoverFade {
    from: f32,
    target: f32,
    started: Instant,
}

impl HoverFade {
    pub(super) fn new(from: f32, target: f32, now: Instant) -> Self {
        Self {
            from,
            target,
            started: now,
        }
    }

    pub(super) fn target(self) -> f32 {
        self.target
    }

    pub(super) fn amount(self, now: Instant, duration: Duration) -> f32 {
        if self.from == self.target || duration.is_zero() {
            return self.target;
        }
        self.from + (self.target - self.from) * self.progress(now, duration)
    }

    fn progress(self, now: Instant, duration: Duration) -> f32 {
        if duration.is_zero() {
            return 1.;
        }
        (now.duration_since(self.started).as_secs_f32() / duration.as_secs_f32()).min(1.)
    }

    fn eased(self, now: Instant, duration: Duration, ease: CubicBezier) -> f32 {
        self.from + (self.target - self.from) * ease.ease(self.progress(now, duration))
    }
}

/// Selection bounds in the group's own coordinates so scrolling never
/// starts a new transition.
#[derive(Clone, Copy)]
struct SelectionSlide {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    started: Instant,
}

impl SelectionSlide {
    fn progress(self, now: Instant, duration: Duration) -> f32 {
        if duration.is_zero() || self.from == self.to {
            return 1.;
        }
        (now.duration_since(self.started).as_secs_f32() / duration.as_secs_f32()).min(1.)
    }

    fn bounds(self, amount: f32) -> Bounds<Pixels> {
        let from = self.from;
        let to = self.to;
        Bounds::new(
            from.origin + (to.origin - from.origin) * amount,
            size(
                from.size.width + (to.size.width - from.size.width) * amount,
                from.size.height + (to.size.height - from.size.height) * amount,
            ),
        )
    }
}

fn selection_slide(
    selected: Rc<Cell<Option<Bounds<Pixels>>>>,
    tokens: &Tokens,
) -> impl IntoElement + use<> {
    let reduced = tokens.preferences().reduced_motion;
    let motion = tokens.motion;
    let duration = if reduced {
        motion.reduced
    } else {
        motion.durations.medium
    };
    let radius = tokens
        .radii
        .concentric(tokens.radii.group, tokens.controls.segmented.padding);
    let (fill, _, _) = segment_style(true, tokens);
    let shadow = (!tokens.preferences().high_contrast).then(|| contact_shadow(tokens));
    canvas(
        move |_, window, _| {
            window.with_global_id("segmented-highlight".into(), |id, window| {
                window.with_element_state(
                    id,
                    |state: Option<Rc<Cell<Option<SelectionSlide>>>>, _| {
                        let state = state.unwrap_or_default();
                        (state.clone(), state)
                    },
                )
            })
        },
        move |group, state, window, _| {
            let Some(target) = selected.get() else {
                state.set(None);
                return;
            };
            let target = Bounds::new(target.origin - group.origin, target.size);
            let now = Instant::now();
            let mut slide = state.get().unwrap_or(SelectionSlide {
                from: target,
                to: target,
                started: now,
            });
            if slide.to != target {
                let from = if reduced {
                    slide.to
                } else {
                    slide.bounds(motion.ease_in_out.ease(slide.progress(now, duration)))
                };
                slide = SelectionSlide {
                    from,
                    to: target,
                    started: now,
                };
            }
            state.set(Some(slide));
            let progress = slide.progress(now, duration);
            if progress < 1. {
                window.request_animation_frame();
            }
            let mut paint = |bounds: Bounds<Pixels>, opacity| {
                let bounds = Bounds::new(bounds.origin + group.origin, bounds.size);
                let corners = Corners::all(px(radius).min(bounds.size.height / 2.));
                if opacity == 1.
                    && let Some(shadow) = &shadow
                {
                    window.paint_drop_shadows(bounds, corners, shadow);
                }
                window.paint_quad(quad(
                    bounds,
                    corners,
                    Rgba {
                        a: fill.a * opacity,
                        ..fill
                    },
                    px(0.),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            };
            if reduced && progress < 1. {
                paint(slide.from, 1. - progress);
                paint(slide.to, progress);
            } else {
                paint(slide.bounds(motion.ease_in_out.ease(progress)), 1.);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Paint pressure on a control's face while preserving its layout and hitbox.
/// Sliders register the press on the whole track and paint it on the thumb.
#[derive(Clone, Copy, Default)]
pub(crate) struct PressVisual {
    pub(super) amount: f32,
    position: Point<Pixels>,
    pressed_at: Option<Instant>,
}

impl PressVisual {
    fn transform(
        self,
        face: Bounds<Pixels>,
        depth: f32,
        strength: f32,
    ) -> gpui_kit::ProjectiveTransform {
        let [x, y] = press_position(face, self.position);
        let tilt = 14. * self.amount * strength;
        gpui_kit::ProjectiveTransform {
            perspective: px(180.),
            recession: px(depth * self.amount),
            rotate_x: gpui_kit::Radians(((0.5 - y) * tilt).to_radians()),
            rotate_y: gpui_kit::Radians(((x - 0.5) * tilt).to_radians()),
        }
    }

    /// Recede toward the pressed side while the layout keeps its hitbox.
    pub(super) fn recessed(self, bounds: Bounds<Pixels>, depth: f32) -> Bounds<Pixels> {
        let depth = depth * self.amount;
        if depth == 0. {
            return bounds;
        }
        let [x, y] = press_position(bounds, self.position);
        let scale = 180. / (180. + depth);
        let center = bounds.center() + point(px((x - 0.5) * depth), px((y - 0.5) * depth));
        Bounds::centered_at(
            center,
            size(bounds.size.width * scale, bounds.size.height * scale),
        )
    }

    pub(super) fn light(
        self,
        direction: &SurfaceLight,
        bounds: Bounds<Pixels>,
        aim: [f32; 2],
        travel: f32,
    ) -> [f32; 2] {
        let Some(start) = self.pressed_at.filter(|_| self.amount > 0.) else {
            return aim;
        };
        let incident = direction.incident(start, aim);
        let contact = press_position(bounds, self.position);
        std::array::from_fn(|axis| {
            // Reduce travel along a long face. Approach the edge smoothly so
            // dragging farther still changes the reflection near the rim.
            let span = [f32::from(bounds.size.width), f32::from(bounds.size.height)];
            let aspect = span[0].min(span[1]) / span[axis].max(1.);
            let shift = (0.5 - contact[axis]) * travel * aspect.sqrt();
            let origin = incident[axis];
            let room = if shift < 0. { origin } else { 1. - origin };
            let reflected = if room > 0. {
                origin + room * (shift / room).tanh()
            } else {
                origin
            };
            aim[axis] + (reflected - aim[axis]) * self.amount
        })
    }

    /// The offset that carries a control's contents with its pressed face.
    ///
    /// The face recedes toward the pointer, so its centre moves. Every item
    /// of the control follows that move by the same vector, which keeps the
    /// parts of a control together. The set also dips into the contact
    /// shadow, so a press in the middle still reads as a press.
    pub(super) fn content_offset(
        self,
        bounds: Bounds<Pixels>,
        depth: f32,
        sink: f32,
    ) -> Point<Pixels> {
        let face = self.recessed(bounds, depth);
        face.center() - bounds.center() + point(px(0.), px(sink * self.amount))
    }
}

struct ThumbPaint {
    body: Background,
    edge: Rgba,
    resting: BoxShadow,
    down: BoxShadow,
}

struct Pressure {
    state: Rc<RefCell<Option<Rc<Cell<PressureState>>>>>,
    duration: Duration,
    ease: CubicBezier,
    recess_in_paint: bool,
}

#[derive(Clone, Copy)]
struct PressureState {
    bounds: Bounds<Pixels>,
    fade: HoverFade,
    position: Point<Pixels>,
    pointer: Point<Pixels>,
    contact: Option<ContactMotion>,
    pressed_at: Option<Instant>,
}

/// Interpolate the contact in face coordinates. A slider thumb can move
/// under the pointer without adding any lag to the actual slider value.
#[derive(Clone, Copy)]
struct ContactMotion {
    from: [f32; 2],
    to: [f32; 2],
    started: Instant,
}

impl PressureState {
    fn begin(&mut self, position: Point<Pixels>, now: Instant) {
        self.position = position;
        self.pointer = position;
        self.contact = None;
        self.pressed_at = Some(now);
    }

    fn follow_contact(&mut self, now: Instant, duration: Duration, ease: CubicBezier) -> bool {
        if self.fade.target == 0. {
            return false;
        }
        if duration.is_zero() {
            self.position = self.pointer;
            self.contact = None;
            return false;
        }
        let target = press_position(self.bounds, self.pointer);
        let motion = self.contact.get_or_insert(ContactMotion {
            from: target,
            to: target,
            started: now,
        });
        let elapsed = now.duration_since(motion.started);
        let current = if elapsed >= duration || motion.from == motion.to {
            motion.to
        } else {
            let progress = ease.ease(elapsed.as_secs_f32() / duration.as_secs_f32());
            std::array::from_fn(|axis| {
                motion.from[axis] + (motion.to[axis] - motion.from[axis]) * progress
            })
        };
        if motion.to != target {
            motion.from = current;
            motion.to = target;
            motion.started = now;
        }
        self.position = self.bounds.origin
            + point(
                self.bounds.size.width * current[0],
                self.bounds.size.height * current[1],
            );
        current != target
    }

    fn target(&mut self, target: f32, duration: Duration, ease: CubicBezier) {
        let now = Instant::now();
        self.fade = HoverFade {
            from: self.fade.eased(now, duration, ease),
            target,
            started: now,
        };
    }
}

impl Pressure {
    fn new(tokens: &Tokens) -> Self {
        let duration = if tokens.preferences().reduced_motion {
            tokens.motion.reduced
        } else {
            tokens.motion.durations.micro
        };
        Self {
            state: Rc::default(),
            duration,
            ease: tokens.motion.ease_out,
            recess_in_paint: true,
        }
    }

    fn projective(tokens: &Tokens) -> Self {
        Self {
            recess_in_paint: false,
            ..Self::new(tokens)
        }
    }

    fn projection(&self, tokens: &Tokens, padding: Pixels) -> Option<ProjectedPressure> {
        let state = self.state.clone();
        let duration = self.duration;
        let ease = self.ease;
        (!tokens.preferences().reduced_motion && !tokens.preferences().high_contrast).then_some(
            ProjectedPressure {
                pose: Box::new(move || {
                    state
                        .borrow()
                        .as_ref()
                        .map_or_else(PressVisual::default, |state| {
                            let state = state.get();
                            PressVisual {
                                amount: state.fade.eased(Instant::now(), duration, ease),
                                position: state.position,
                                pressed_at: state.pressed_at,
                            }
                        })
                }),
                depth: tokens.controls.lighting.press_offset,
                tilt: 1.,
                padding,
                face: None,
            },
        )
    }

    fn track(&self, control: Stateful<Div>) -> Stateful<Div> {
        self.track_where(control, true, |_, _, _| true)
    }

    fn track_where(
        &self,
        control: Stateful<Div>,
        is_control: bool,
        accepts: impl Fn(Point<Pixels>, &Window, &mut App) -> bool + 'static,
    ) -> Stateful<Div> {
        let link = self.state.clone();
        let duration = self.duration;
        let ease = self.ease;
        let projective = !self.recess_in_paint;
        control.on_mouse_down(MouseButton::Left, move |event, window, cx| {
            if is_control {
                cx.default_global::<ButtonLightFocus>().control_down = true;
            }
            if accepts(event.position, window, cx)
                && let Some(state) = link.borrow().as_ref()
            {
                let now = Instant::now();
                let light = cx.default_global::<ButtonLightFocus>();
                light.projective = projective;
                if is_control {
                    light.press = Some((window.window_handle(), event.position));
                    light.depth = Rc::downgrade(state);
                }
                let mut press = state.get();
                press.begin(event.position, now);
                press.target(1., duration, ease);
                state.set(press);
                window.refresh();
            }
        })
    }

    fn layer(&self, radius: f32, tokens: &Tokens) -> impl IntoElement + use<> {
        self.shade(radius, tokens, None, None)
    }

    fn thumb(&self, size: f32, style: DropletStyle, tokens: &Tokens) -> impl IntoElement + use<> {
        let edge = if tokens.preferences().high_contrast {
            bar_edge(tokens)
        } else {
            transparent_black().into()
        };
        let thumb = ThumbPaint {
            body: droplet_gradient(style),
            edge,
            resting: level_shadow_layer(tokens.meniscus().droplet.shadow.contact),
            down: level_shadow_layer(tokens.controls.slider.pressed_thumb_shadow),
        };
        self.shade(size / 2., tokens, None, Some(thumb))
    }

    fn shade(
        &self,
        radius: f32,
        tokens: &Tokens,
        panel: Option<Rc<Cell<PressVisual>>>,
        thumb: Option<ThumbPaint>,
    ) -> impl IntoElement + use<> {
        let link = self.state.clone();
        let reduced = tokens.preferences().reduced_motion;
        let duration = self.duration;
        let lighting = tokens.controls.lighting;
        let opacity = if panel.is_some() {
            lighting.panel_press_shade
        } else {
            lighting.press_shade
        };
        let shade = to_rgba(Color::black().with_opacity(opacity));
        let ease = self.ease;
        let offset = if reduced || !self.recess_in_paint {
            0.
        } else if panel.is_some() {
            lighting.panel_press_offset
        } else {
            lighting.press_offset
        };
        let visual = panel;
        canvas(
            move |bounds, window, _| {
                window.with_global_id("press-depth".into(), |id, window| {
                    window.with_element_state(id, |state: Option<Rc<Cell<PressureState>>>, _| {
                        let state = state.unwrap_or_else(|| {
                            Rc::new(Cell::new(PressureState {
                                bounds,
                                fade: HoverFade {
                                    from: 0.,
                                    target: 0.,
                                    started: Instant::now(),
                                },
                                position: Point::default(),
                                pointer: Point::default(),
                                contact: None,
                                pressed_at: None,
                            }))
                        });
                        let mut pressed = state.get();
                        pressed.bounds = bounds;
                        let now = Instant::now();
                        let following = !reduced && pressed.follow_contact(now, duration, ease);
                        state.set(pressed);
                        let amount = pressed.fade.eased(now, duration, ease);
                        if let Some(visual) = &visual {
                            visual.set(PressVisual {
                                amount,
                                position: pressed.position,
                                pressed_at: pressed.pressed_at,
                            });
                        }
                        link.replace(Some(state.clone()));
                        ((state.clone(), amount, following), state)
                    })
                })
            },
            move |bounds, (state, amount, following), window, _| {
                let press = state.get();
                if press.fade.target == 1. {
                    let moving = state.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                        if phase == DispatchPhase::Capture {
                            let mut press = moving.get();
                            press.pointer = event.position;
                            if event.pressed_button != Some(MouseButton::Left) {
                                press.target(0., duration, ease);
                            }
                            moving.set(press);
                            window.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let mut press = state.get();
                            press.target(0., duration, ease);
                            state.set(press);
                            window.refresh();
                        }
                    });
                }
                if following || amount != press.fade.target {
                    window.request_animation_frame();
                }
                let frame = PressVisual {
                    amount,
                    position: press.position,
                    pressed_at: press.pressed_at,
                };
                let bounds = frame.recessed(bounds, offset);
                let corner =
                    Corners::all(px(radius).min(bounds.size.width.min(bounds.size.height) / 2.));
                if let Some(thumb) = &thumb {
                    let shadow = BoxShadow {
                        color: blend_toward(
                            thumb.resting.color.into(),
                            thumb.down.color.into(),
                            amount,
                        )
                        .into(),
                        offset: thumb.resting.offset
                            + (thumb.down.offset - thumb.resting.offset) * amount,
                        blur_radius: thumb.resting.blur_radius
                            + (thumb.down.blur_radius - thumb.resting.blur_radius) * amount,
                        ..thumb.resting
                    };
                    window.paint_drop_shadows(bounds, corner, &[shadow]);
                    window.paint_quad(quad(
                        bounds,
                        corner,
                        thumb.body,
                        px(EDGE),
                        thumb.edge,
                        BorderStyle::Solid,
                    ));
                }
                if amount > 0. {
                    let depth = Rgba {
                        a: shade.a * amount,
                        ..shade
                    };
                    let position = press_position(bounds, press.position);
                    if !reduced && thumb.is_none() {
                        // Like the comparison's pressure gradient, darken the
                        // pressed area and let the shade fade into the face.
                        paint_soft_light(
                            window,
                            bounds,
                            f32::from(corner.top_left),
                            position,
                            [
                                f32::from(bounds.size.width) * 0.8,
                                f32::from(bounds.size.height) * 0.8,
                            ],
                            depth,
                        );
                    } else {
                        let fill = if reduced {
                            depth.into()
                        } else {
                            linear_gradient(
                                light_angle(position),
                                linear_color_stop(depth, 0.),
                                linear_color_stop(Rgba { a: 0., ..depth }, 0.85),
                            )
                        };
                        window.paint_quad(quad(
                            bounds,
                            corner,
                            fill,
                            px(0.),
                            transparent_black(),
                            BorderStyle::Solid,
                        ));
                    }
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

fn press_position(bounds: Bounds<Pixels>, position: Point<Pixels>) -> [f32; 2] {
    let offset = position - bounds.origin;
    [
        (f32::from(offset.x) / f32::from(bounds.size.width.max(px(1.)))).clamp(0., 1.),
        (f32::from(offset.y) / f32::from(bounds.size.height.max(px(1.)))).clamp(0., 1.),
    ]
}

#[cfg(test)]
pub(crate) fn press_button(control: Stateful<Div>, radius: f32, tokens: &Tokens) -> Stateful<Div> {
    let pressure = Pressure::new(tokens);
    pressure
        .track(control.relative())
        .child(pressure.layer(radius, tokens))
}

/// Exposed card background accepts a shallow press after its children handle input.
pub(crate) fn press_panel(
    control: Stateful<Div>,
    content: impl IntoElement,
    card: Bounds<Pixels>,
    radius: f32,
    tokens: &Tokens,
) -> (Stateful<Div>, Rc<Cell<PressVisual>>) {
    let pressure = Pressure::projective(tokens);
    let progress = Rc::new(Cell::new(PressVisual::default()));
    let control = control.capture_any_mouse_down(|_, _, cx| {
        cx.default_global::<ButtonLightFocus>().control_down = false;
    });
    let control = pressure
        .track_where(control, false, move |at, _, cx| {
            card.contains(&at) && !cx.default_global::<ButtonLightFocus>().control_down
        })
        .child(pressure.shade(radius, tokens, Some(progress.clone()), None))
        .child(content);
    (control, progress)
}

pub(crate) fn project_panel(
    body: impl IntoElement,
    progress: Rc<Cell<PressVisual>>,
    card: Bounds<Pixels>,
    tokens: &Tokens,
    on_pose: impl Fn(Option<gpui_kit::ProjectiveTransform>) + 'static,
) -> impl IntoElement {
    let depth = tokens.controls.lighting.panel_press_offset;
    let tilt = depth / tokens.controls.lighting.press_offset.max(depth).max(1.);
    projected_content(
        body,
        (!tokens.preferences().reduced_motion && !tokens.preferences().high_contrast).then_some(
            ProjectedPressure {
                pose: Box::new(move || {
                    let visual = progress.get();
                    on_pose((visual.amount > 0.).then(|| visual.transform(card, depth, tilt)));
                    visual
                }),
                depth,
                tilt,
                padding: px(0.),
                face: Some(card),
            },
        ),
    )
}

/// Exclude an input from the panel's background press.
pub(crate) fn block_panel_press(control: Stateful<Div>) -> Stateful<Div> {
    control.on_mouse_down(MouseButton::Left, |_, _, cx| {
        cx.default_global::<ButtonLightFocus>().control_down = true;
    })
}

struct RecessedContent<F> {
    child: AnyElement,
    offset: F,
    projection: Option<ProjectedPressure>,
}

struct ProjectedPressure {
    pose: Box<dyn Fn() -> PressVisual>,
    depth: f32,
    tilt: f32,
    padding: Pixels,
    face: Option<Bounds<Pixels>>,
}

fn projected_content(
    child: impl IntoElement,
    effect: Option<ProjectedPressure>,
) -> impl IntoElement {
    RecessedContent {
        child: child.into_any_element(),
        offset: |_, _: &Window, _: &mut App| Point::default(),
        projection: effect,
    }
}

/// Add the shared press response to a composed control and all its contents,
/// while keeping layout, focus, and hit testing in their original bounds.
pub(crate) fn projective_press(
    control: Stateful<Div>,
    tokens: &Tokens,
) -> impl IntoElement + use<> {
    let pressure = Pressure::projective(tokens);
    let padding = px(tokens.controls.lighting.press_offset + 2.);
    let tracked = pressure
        .track(control)
        .child(pressure.layer(tokens.radii.button, tokens));
    projected_content(tracked, pressure.projection(tokens, padding))
}

/// Disabled controls do not tilt, but their area still belongs to the
/// control. Pressing one must not depress the panel beneath it.
pub(crate) fn maybe_projective_press(
    control: Stateful<Div>,
    tokens: &Tokens,
    enabled: bool,
) -> AnyElement {
    if enabled {
        projective_press(control, tokens).into_any_element()
    } else {
        block_panel_press(control).into_any_element()
    }
}

impl<F> IntoElement for RecessedContent<F>
where
    F: Fn(Bounds<Pixels>, &Window, &mut App) -> Point<Pixels> + 'static,
{
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<F> Element for RecessedContent<F>
where
    F: Fn(Bounds<Pixels>, &Window, &mut App) -> Point<Pixels> + 'static,
{
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let offset = (self.offset)(bounds, window, cx);
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(projection) = &self.projection {
            let visual = (projection.pose)();
            let amount = visual.amount;
            if amount > 0. {
                let face = projection.face.unwrap_or(bounds);
                let transform = visual.transform(face, projection.depth, projection.tilt);
                let padding = point(projection.padding, projection.padding);
                let source =
                    Bounds::from_corners(bounds.origin - padding, bounds.bottom_right() + padding);
                window.paint_projective_layer(source, face.center(), transform, |window| {
                    self.child.paint(window, cx);
                });
                return;
            }
        }
        self.child.paint(window, cx);
    }
}

/// Recess the contents along with the interactive face, leaving the control's
/// activation bounds and keyboard focus ring in place.
///
/// Every part of a control that moves under the pointer must sit in one of
/// these. They share the face's offset, so the parts of a control stay
/// together while it is pressed.
pub(crate) fn press_content<C: IntoElement>(
    content: C,
    tokens: &Tokens,
) -> impl IntoElement + use<C> {
    let follow = !tokens.preferences().reduced_motion && !tokens.preferences().high_contrast;
    let offset = tokens.controls.lighting.press_offset;
    let sink = tokens.controls.lighting.press_sink;
    let duration = tokens.motion.durations.micro;
    let ease = tokens.motion.ease_out;
    RecessedContent {
        child: content.into_any_element(),
        offset: move |bounds: Bounds<Pixels>, window: &Window, cx: &mut App| {
            let focus = cx.default_global::<ButtonLightFocus>();
            if follow
                && focus
                    .press
                    .is_some_and(|(owner, _)| owner == window.window_handle())
                && let Some(state) = focus.depth.upgrade()
            {
                let state = state.get();
                if state.bounds.contains(&bounds.center()) && !focus.projective {
                    let amount = state.fade.eased(Instant::now(), duration, ease);
                    let visual = PressVisual {
                        amount,
                        position: state.position,
                        pressed_at: state.pressed_at,
                    };
                    return visual.content_offset(state.bounds, offset, sink);
                }
            }
            Point::default()
        },
        projection: None,
    }
}

#[derive(Default)]
struct ButtonLightFocus {
    control_down: bool,
    projective: bool,
    hover: Option<(AnyWindowHandle, Weak<Cell<HoverFade>>, Duration)>,
    press: Option<(AnyWindowHandle, Point<Pixels>)>,
    depth: Weak<Cell<PressureState>>,
}

impl Global for ButtonLightFocus {}

pub(super) fn rim_light_scale(window: &Window, cx: &mut App) -> f32 {
    let focus = cx.default_global::<ButtonLightFocus>();
    let Some((owner, hover, duration)) = &focus.hover else {
        return 1.;
    };
    if *owner != window.window_handle() {
        return 1.;
    }
    hover.upgrade().map_or(1., |hover| {
        let amount = hover.get().amount(Instant::now(), *duration);
        1. - 0.4 * amount
    })
}

fn button_press(
    window: &Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    motion: &Motion,
) -> PressVisual {
    let focus = cx.default_global::<ButtonLightFocus>();
    if focus
        .press
        .is_some_and(|(owner, at)| owner == window.window_handle() && bounds.contains(&at))
        && let Some(state) = focus.depth.upgrade()
    {
        let state = state.get();
        return PressVisual {
            amount: state
                .fade
                .eased(Instant::now(), motion.durations.micro, motion.ease_out),
            position: state.position,
            pressed_at: state.pressed_at,
        };
    }
    PressVisual::default()
}

fn fade_hover(
    control: Stateful<Div>,
    radius: f32,
    tokens: &Tokens,
    pressed: Option<Rgba>,
    droplet: Option<DropletStyle>,
    recess: bool,
    background: impl Fn(f32) -> Rgba + 'static,
) -> Stateful<Div> {
    let duration = if tokens.preferences().reduced_motion {
        tokens.motion.reduced
    } else {
        tokens.motion.durations.micro
    };
    let link = Rc::new(RefCell::new(
        None::<(Bounds<Pixels>, Rc<Cell<HoverFade>>, SurfaceLight)>,
    ));
    let on_hover = link.clone();
    let on_move = link.clone();
    let settle = tokens.motion.durations.hero;
    let rest = droplet.map_or([0.32, 0.07], |style| [style.glint_x, style.glint_y]);
    let high_contrast = tokens.preferences().high_contrast;
    let pointer_light = !high_contrast && !tokens.preferences().reduced_motion;
    let press_curve = tokens.motion.ease_out;
    let press_offset = tokens.controls.lighting.press_offset;
    let glint = to_rgba(Color::white());
    let light = tokens.control_light();
    let press_motion = tokens.motion;
    let light_travel = f32::from(tokens.controls.lighting.press_light_travel.percent()) / 100.;
    let glow_white = f32::from(tokens.controls.lighting.button_glow_white.percent()) / 100.;
    let fill = canvas(
        move |bounds, window, _| {
            window.with_global_id("hover-fade".into(), |id, window| {
                window.with_element_state(
                    id,
                    |state: Option<(Rc<Cell<HoverFade>>, SurfaceLight)>, window| {
                        let now = Instant::now();
                        let state = state.unwrap_or_else(|| {
                            (
                                Rc::new(Cell::new(HoverFade::new(0., 0., now))),
                                SurfaceLight::default(),
                            )
                        });
                        let fade = state.0.get();
                        let amount = fade.eased(now, duration, press_curve);
                        if amount != fade.target {
                            window.request_animation_frame();
                        }
                        link.replace(Some((bounds, state.0.clone(), state.1.clone())));
                        ((amount, state.1.clone()), state)
                    },
                )
            })
        },
        move |bounds, (amount, direction), window, cx| {
            let press = button_press(window, cx, bounds, &press_motion);
            let face = press.recessed(
                bounds,
                if pointer_light && recess {
                    press_offset
                } else {
                    0.
                },
            );
            let base = background(if high_contrast { amount } else { amount * 0.6 });
            let base = pressed
                .filter(|_| !pointer_light)
                .map_or(base, |pressed| blend_toward(base, pressed, press.amount));
            let corner = px(radius).min(face.size.width.min(face.size.height) / 2.);
            window.paint_quad(quad(
                face,
                Corners::all(corner),
                base,
                px(0.),
                transparent_black(),
                BorderStyle::Solid,
            ));
            if !high_contrast && (amount > 0. || droplet.is_some()) {
                let color = droplet.map_or(glint, |style| {
                    blend_toward(style.sheen, style.glint, amount)
                });
                let width = f32::from(face.size.width);
                let height = f32::from(face.size.height);
                if width > 0. && height > 0. {
                    let opacity = if droplet.is_some() {
                        0.2 + light * amount
                    } else {
                        light * amount
                    };
                    let [x, y] = if pointer_light {
                        let aim = direction.position_from(rest, window);
                        press.light(&direction, bounds, aim, light_travel)
                    } else {
                        rest
                    };
                    // Keep a trace of the material tone while brightening its face.
                    let color = blend_toward(
                        color,
                        Rgba {
                            a: color.a,
                            ..glint
                        },
                        glow_white,
                    );
                    // The ellipse follows the pointer up to the face's edge.
                    paint_soft_light(
                        window,
                        face,
                        f32::from(corner),
                        [x, y],
                        [width * 0.6, height * 0.6],
                        Rgba {
                            a: color.a * opacity * 0.65,
                            ..color
                        },
                    );
                }
            }
        },
    )
    .absolute()
    .inset_0();
    control.child(
        div()
            .absolute()
            .inset_0()
            .id("hover-fade-fill")
            .when(pointer_light, |layer| {
                layer.on_mouse_move(move |event, window, _| {
                    if let Some((bounds, _, light)) = on_move.borrow().as_ref() {
                        light.aim_from(
                            rest,
                            press_position(*bounds, event.position),
                            duration,
                            window,
                        );
                    }
                })
            })
            .on_hover(move |hovered, window, cx| {
                if let Some((bounds, state, light)) = on_hover.borrow().as_ref() {
                    if pointer_light {
                        let target = if *hovered {
                            press_position(*bounds, window.mouse_position())
                        } else {
                            rest
                        };
                        light.aim_from(
                            rest,
                            target,
                            if *hovered { duration } else { settle },
                            window,
                        );
                    }
                    let target = if *hovered { 1. } else { 0. };
                    let fade = state.get();
                    if fade.target != target {
                        let now = Instant::now();
                        state.set(HoverFade {
                            from: fade.eased(now, duration, press_curve),
                            target,
                            started: now,
                        });
                        if *hovered && !high_contrast {
                            cx.default_global::<ButtonLightFocus>().hover =
                                Some((window.window_handle(), Rc::downgrade(state), duration));
                        }
                        window.refresh();
                    }
                }
            })
            .child(fill),
    )
}

/// A softly tinted face with a single highlight as the pointer crosses it.
fn droplet_body(
    id: SharedString,
    resting: DropletStyle,
    hovered: DropletStyle,
    tokens: &Tokens,
) -> Stateful<Div> {
    let body = div()
        .id(ElementId::from(format!("{id}-body")))
        .absolute()
        .inset_0()
        .rounded_full()
        .border_1()
        .border_color(if tokens.preferences().high_contrast {
            to_rgba(tokens.fallbacks.edge)
        } else {
            transparent_black().into()
        });
    fade_hover(
        body,
        radius(MaterialType::Droplet, tokens),
        tokens,
        None,
        Some(resting),
        false,
        move |amount| {
            let resting = blend_toward(resting.body_bottom, resting.body_top, 0.5);
            let hovered = blend_toward(hovered.body_bottom, hovered.body_top, 0.5);
            blend_toward(resting, hovered, amount)
        },
    )
}

/// The action button's diffuse shadow under the body.
fn droplet_shadow(tokens: &Tokens) -> Vec<BoxShadow> {
    vec![shadow_layer(tokens.meniscus().droplet.shadow.key)]
}

/// The droplet's shadow while it is pressed: smaller and tighter. §4.2
fn droplet_pressed_shadow(tokens: &Tokens) -> Vec<BoxShadow> {
    vec![shadow_layer(tokens.meniscus().droplet.pressed.shadow)]
}

/// One layer of a shadow.
pub(super) fn shadow_layer(layer: ShadowLayer) -> BoxShadow {
    BoxShadow {
        color: to_rgba(layer.color).into(),
        offset: point(px(0.), px(layer.y)),
        blur_radius: px(layer.sigma * 2.),
        spread_radius: px(0.),
        inset: false,
    }
}

/// A droplet's body gradient, from its top to its bottom.
fn droplet_gradient(style: DropletStyle) -> Background {
    vertical_gradient(style.body_bottom, style.body_top)
}

/// A vertical gradient, from `bottom` to `top`.
///
/// GPUI's gradient angle of 0 runs from the bottom of the element to its top,
/// and the stops' percentages place them along that line.
fn vertical_gradient(bottom: Rgba, top: Rgba) -> Background {
    linear_gradient(
        0.,
        linear_color_stop(bottom, 0.),
        linear_color_stop(top, 1.),
    )
}

/// The renderer samples the Gaussian up to three standard deviations.
fn shadow_reach(layer: ShadowLayer) -> Pixels {
    px(3. * layer.sigma + layer.y.abs())
}

fn level_shadow_layer(layer: ShadowLayer) -> BoxShadow {
    BoxShadow {
        blur_radius: px(layer.sigma),
        ..shadow_layer(layer)
    }
}

/// Clip the shadow to the outside so that it cannot darken the translucent
/// face or the unfilled part of a track.
fn level_shadow(layer: ShadowLayer, radius: f32) -> impl IntoElement {
    let shadow = level_shadow_layer(layer);
    let reach = shadow_reach(layer);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if reach <= px(0.) || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                return;
            }
            let corners =
                Corners::all(px(radius).min(bounds.size.height.min(bounds.size.width) / 2.));
            let outer = bounds.dilate(reach);
            let horizontal = size(outer.size.width, reach);
            let vertical = size(reach, bounds.size.height);
            for strip in [
                Bounds::new(outer.origin, horizontal),
                Bounds::new(point(outer.left(), bounds.bottom()), horizontal),
                Bounds::new(point(outer.left(), bounds.top()), vertical),
                Bounds::new(point(bounds.right(), bounds.top()), vertical),
            ] {
                window.with_content_mask(Some(gpui_kit::ContentMask { bounds: strip }), |window| {
                    window.paint_drop_shadows(bounds, corners, std::slice::from_ref(&shadow));
                });
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// The slider and OSD share the same track, including its fill and shadow.
fn level_body(fraction: Option<f32>, tokens: &Tokens) -> Div {
    let fraction = fraction.unwrap_or(0.);
    let Slider {
        track, off, shadow, ..
    } = tokens.controls.slider;
    let high_contrast = tokens.preferences().high_contrast;
    div()
        .relative()
        .w_full()
        .h(px(track))
        .rounded_full()
        .bg(to_rgba(off))
        .when(!high_contrast, |body| {
            body.child(level_shadow(shadow, track / 2.))
        })
        .child(level_fill(fraction, tokens))
}

/// Shared highlight and lower-edge shading for active switches and levels.
fn level_fill(fraction: f32, tokens: &Tokens) -> Div {
    let Slider {
        fill_shade,
        fill_sheen,
        ..
    } = tokens.controls.slider;
    let high_contrast = tokens.preferences().high_contrast;
    let accent = to_rgba(tokens.accent);
    let dark = to_rgba(Color::black().with_opacity(fill_shade).over(tokens.accent));
    let sheen = to_rgba(Color::white().with_opacity(fill_sheen));
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(relative(fraction))
        .rounded_full()
        .bg(if high_contrast {
            accent.into()
        } else {
            vertical_gradient(dark, accent)
        })
        .when(!high_contrast, |fill| {
            fill.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(linear_gradient(
                        0.,
                        linear_color_stop(Rgba { a: 0., ..sheen }, 0.5),
                        linear_color_stop(sheen, 1.),
                    )),
            )
        })
}

/// A read-only level track.
pub(crate) fn level_indicator(percent: u8, tokens: &Tokens) -> Div {
    level_body(Some(f32::from(percent.min(100)) / 100.), tokens)
        .debug_selector(|| "osd-level-track".to_owned())
}

fn droplet_glint(
    knob: Stateful<Div>,
    style: DropletStyle,
    tokens: &Tokens,
    thumb: Option<(&Pressure, ThumbLight)>,
) -> Stateful<Div> {
    let (pressure, thumb_light) = thumb.unzip();
    let light = tokens.control_light();
    let press_motion = tokens.motion;
    let light_travel = f32::from(tokens.controls.lighting.press_light_travel.percent()) / 100.;
    let follow = !tokens.preferences().reduced_motion;
    let depth = pressure
        .filter(|pressure| pressure.recess_in_paint)
        .map_or(0., |_| tokens.controls.lighting.press_offset);
    let hover_only = pressure.is_some();
    let pressure = pressure.map(|pressure| (pressure.state.clone(), pressure.duration));
    lit_edge(
        knob,
        tokens,
        hover_only,
        thumb_light,
        move |bounds, direction, opacity, window, cx| {
            let [x, y] = if hover_only {
                direction.position_from(THUMB_REST, window)
            } else {
                direction.position(window)
            };
            let visual = pressure
                .as_ref()
                .and_then(|(pressure, duration)| {
                    let pressed = pressure.borrow().as_ref()?.get();
                    Some(PressVisual {
                        amount: pressed.fade.eased(
                            Instant::now(),
                            *duration,
                            press_motion.ease_out,
                        ),
                        position: pressed.position,
                        pressed_at: pressed.pressed_at,
                    })
                })
                .unwrap_or_default();
            let opacity = opacity.max(visual.amount);
            if opacity <= 0. {
                return;
            }
            let aim = [x, y].map(|axis| axis.clamp(0.28, 0.72));
            let [x, y] = if follow {
                let press = if hover_only {
                    visual
                } else {
                    button_press(window, cx, bounds, &press_motion)
                };
                press.light(direction, bounds, aim, light_travel)
            } else {
                aim
            };
            // Only constrain the incoming light. The reflected spot can
            // travel to the edge, where the circular face clips the light.
            let face = visual.recessed(bounds, if follow { depth } else { 0. });
            let height = f32::from(face.size.height);
            paint_soft_light(
                window,
                face,
                height / 2.,
                [x, y],
                [height * 0.28; 2],
                Rgba {
                    a: style.glint.a * light * opacity,
                    ..style.glint
                },
            );
        },
    )
}

/// Give an interactive face the standard hover, cursor light, and press.
/// Add the visible contents after the face so the fill stays behind them.
#[cfg(test)]
pub(crate) fn control_face(
    control: Stateful<Div>,
    radius: f32,
    tokens: &Tokens,
    [resting, hovered, pressed]: [Rgba; 3],
) -> Stateful<Div> {
    let control = fade_hover(
        control,
        radius,
        tokens,
        Some(pressed),
        None,
        true,
        move |amount| blend_toward(resting, hovered, amount),
    );
    press_button(control, radius, tokens)
}

/// Give an interactive face its shared hover and pointer light without adding
/// a second press tracker. Wrap the completed control with [`projective_press`].
pub(crate) fn control_face_projective(
    control: Stateful<Div>,
    radius: f32,
    tokens: &Tokens,
    [resting, hovered, pressed]: [Rgba; 3],
) -> Stateful<Div> {
    fade_hover(
        control,
        radius,
        tokens,
        Some(pressed),
        None,
        true,
        move |amount| blend_toward(resting, hovered, amount),
    )
}

/// The raised container used for settings and system level controls.
pub(crate) fn level_well(id: impl Into<ElementId>, tokens: &Tokens) -> Stateful<Div> {
    let radius = tokens
        .radii
        .button
        .max(tokens.inset_radius())
        .min(tokens.radii.container);
    let slider = tokens.controls.slider;
    let well = block_panel_press(div().id(id))
        .relative()
        .flex_shrink_0()
        .px(px(slider.well_inset))
        .pt(px(slider.well_top))
        .text_size(px(slider.label_size))
        .font_weight(FontWeight::SEMIBOLD)
        .rounded(px(radius));
    if tokens.preferences().high_contrast {
        let (hovered, _, _) = ghost_style(ControlState::Hovered, tokens);
        well.hover(move |style| style.bg(hovered))
    } else {
        crate::theme::materials::raised_rim(
            well.child(level_shadow(slider.well_shadow, radius)),
            radius,
            tokens,
        )
    }
}

/// The value a pointer at `position` names on a track of `bounds`.
fn level_at(bounds: Bounds<Pixels>, position: Point<Pixels>, span: u8) -> u8 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0;
    }
    let offset = f32::from(position.x) - f32::from(bounds.origin.x);
    ((offset / width).clamp(0., 1.) * f32::from(span)).round() as u8
}

/// The source slider, so other sliders ignore pointer motion during its drag.
#[derive(Clone)]
struct SliderDrag(SharedString);

impl Render for SliderDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Give `control` the rings of `shape`, shown only while it has keyboard
/// focus.
fn keyboard_focus(
    control: Stateful<Div>,
    shape: FocusShape,
    radius: f32,
    tokens: &Tokens,
) -> Stateful<Div> {
    control
        .focus_visible(|style| style.text_bg(FOCUS_MARK))
        .child(rings(focus_rings(shape, tokens), radius, |window| {
            window.text_style().background_color == Some(FOCUS_MARK)
        }))
}

/// How far the outermost of `rings` reaches from its control's edge in px.
fn reach(rings: &[Ring]) -> f32 {
    rings
        .iter()
        .map(|ring| ring.gap + ring.width)
        .fold(0., f32::max)
}

/// Pure resolution of where `rings` are painted on `canvas`, the bounds of a
/// control grown by the reach of its outermost ring.
///
/// A ring's corner follows the control's, `radius`, and never exceeds half
/// the ring's shorter side. GPUI paints a quad's radius as given, and a pill
/// names a radius far larger than itself, which would leave the ring without
/// a drawn outline.
fn ring_quads(canvas: Bounds<Pixels>, radius: f32, rings: &[Ring]) -> Vec<RingQuad> {
    let outermost = reach(rings);
    rings
        .iter()
        .map(|ring| {
            let reach = ring.gap + ring.width;
            let bounds = canvas.inset(px(outermost - reach));
            let fits = bounds.size.width.min(bounds.size.height) / 2.;
            RingQuad {
                bounds,
                radius: px(radius + reach).min(fits),
                width: px(ring.width),
                color: ring.color,
            }
        })
        .collect()
}

/// The element that draws `rings` around its parent, a control with a 1 px
/// edge and corners of `radius`, in the frames where `shown` holds. Those
/// are the frames in which its control has the keyboard, so it also brings
/// the control into view.
fn rings(
    rings: Vec<Ring>,
    radius: f32,
    shown: impl Fn(&Window) -> bool + 'static,
) -> impl IntoElement {
    // An absolute child is placed inside its parent's edge.
    let outset = px(-(reach(&rings) + EDGE));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if !shown(window) {
                return;
            }
            reveal(bounds, window, cx);
            for ring in ring_quads(bounds, radius, &rings) {
                window.paint_quad(quad(
                    ring.bounds,
                    Corners::all(ring.radius),
                    transparent_black(),
                    ring.width,
                    ring.color,
                    BorderStyle::default(),
                ));
            }
        },
    )
    .absolute()
    .top(outset)
    .bottom(outset)
    .left(outset)
    .right(outset)
}

/// Scroll the container that is being painted so that `target`, the focused
/// control with its rings, is inside it. It acts once for each control the
/// keyboard reaches, and only on a control that the container holds.
fn reveal(target: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let focused = window.focused(cx).map(|handle| handle.downgrade());
    let reveal = cx.default_global::<Reveal>();
    if reveal.revealed == focused {
        return;
    }
    reveal.revealed = focused;
    let Some((owner, scroll)) = reveal.container.clone() else {
        return;
    };
    let viewport = scroll.bounds();
    // What the container holds is clipped to it. A control painted after
    // the container, beside it, is not.
    let clip = window.content_mask().bounds;
    let slack = px(0.5);
    let held = owner == window.window_handle()
        && clip.left() >= viewport.left() - slack
        && clip.right() <= viewport.right() + slack
        && clip.top() >= viewport.top() - slack
        && clip.bottom() <= viewport.bottom() + slack;
    if !held {
        return;
    }
    let Some(shift) = scroll_shift(
        f32::from(target.top()),
        f32::from(target.bottom()),
        f32::from(viewport.top()),
        f32::from(viewport.bottom()),
    ) else {
        return;
    };
    let offset = scroll.offset();
    let y = (offset.y + px(shift)).clamp(-scroll.max_offset().y, px(0.));
    if y != offset.y {
        scroll.set_offset(point(offset.x, y));
        // The contents were placed before this ran, so the move shows in the
        // next frame.
        window.defer(cx, |window, _| window.refresh());
    }
}

/// How far a scrolling container moves its contents, in px, to bring the
/// span from `top` to `bottom` inside its view from `view_top` to
/// `view_bottom`. Positive moves them down. `None` when the span is inside.
/// A span taller than the view is placed at its top.
fn scroll_shift(top: f32, bottom: f32, view_top: f32, view_bottom: f32) -> Option<f32> {
    if top >= view_top && bottom <= view_bottom {
        None
    } else if top < view_top || bottom - top > view_bottom - view_top {
        Some(view_top - top)
    } else {
        Some(view_bottom - bottom)
    }
}

/// The droplet's contact shadow, the tight one that seats a knob or a mini
/// droplet on its track. A Gaussian of σ spreads about 2σ.
pub(crate) fn contact_shadow(tokens: &Tokens) -> Vec<BoxShadow> {
    let layer = tokens.meniscus().droplet.shadow.contact;
    vec![BoxShadow {
        color: to_rgba(layer.color).into(),
        offset: point(px(0.), px(layer.y)),
        blur_radius: px(layer.sigma * 2.),
        spread_radius: px(0.),
        inset: false,
    }]
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use crate::theme::Preferences;
    use crate::theme::color::{MIN_TEXT_CONTRAST, Opacity};
    use crate::theme::materials::to_color;
    use gpui_kit::size;

    /// A fill as it shows on this surface's frost over the darkest backdrop.
    fn on_frost(fill: Rgba, tokens: &Tokens) -> Color {
        to_color(fill).over(tokens.frost.background.over(Color::black()))
    }

    #[test]
    fn test_theme_controls_level_shadow_layer_thumb_settles_on_press() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let contact = tokens.meniscus().droplet.shadow.contact;
        let pressed = tokens.controls.slider.pressed_thumb_shadow;

        // -- Exec
        let resting = level_shadow_layer(contact);
        let down = level_shadow_layer(pressed);

        // -- Check
        // CSS blur radii of 3 and 2 px correspond to half those values in sigma.
        assert_eq!(resting.blur_radius, px(1.5));
        assert_eq!(down.blur_radius, px(1.));
        assert_eq!(resting.offset.y, px(1.));
        assert_eq!(down.offset.y, px(0.5));
        assert_eq!(resting.color, down.color);
        assert_eq!(shadow_reach(contact), px(5.5));
        assert_eq!(shadow_reach(pressed), px(3.5));
        Ok(())
    }

    #[test]
    fn test_theme_controls_pressure_state_begin_keeps_the_anchor_when_the_thumb_moves() -> Result<()>
    {
        // -- Setup & Fixtures
        let now = Instant::now();
        let bounds = Bounds::new(point(px(10.), px(10.)), size(px(20.), px(20.)));
        let click = point(px(15.), px(25.));
        let mut pressure = PressureState {
            bounds,
            fade: HoverFade::new(0., 0., now),
            position: Point::default(),
            pointer: Point::default(),
            contact: None,
            pressed_at: None,
        };

        // -- Exec
        pressure.begin(click, now);
        pressure.fade = HoverFade::new(1., 1., now);
        let motion = Tokens::default().motion;
        let duration = motion.durations.micro;
        let ease = motion.ease_out;
        assert!(!pressure.follow_contact(now, duration, ease));
        pressure.bounds.origin.x += px(100.);
        pressure.pointer.x += px(100.);
        assert!(!pressure.follow_contact(now, duration, ease));

        // -- Check
        assert_eq!(pressure.pressed_at, Some(now));
        assert_eq!(
            press_position(pressure.bounds, pressure.position),
            [0.25, 0.75]
        );
        assert!(!pressure.bounds.contains(&click));

        // Move across the thumb and reverse before the first tilt settles.
        let initial = pressure.position;
        pressure.pointer.x += px(10.);
        assert!(pressure.follow_contact(now, duration, ease));
        assert_eq!(pressure.position, initial);
        let middle = now + duration / 2;
        assert!(pressure.follow_contact(middle, duration, ease));
        let visible = pressure.position;
        assert!(visible.x > initial.x && visible.x < pressure.pointer.x);
        pressure.pointer = initial;
        assert!(pressure.follow_contact(middle, duration, ease));
        assert_eq!(pressure.position, visible);
        assert!(!pressure.follow_contact(middle + duration, duration, ease));
        assert_eq!(pressure.position, initial);
        pressure.pointer.y -= px(5.);
        assert!(!pressure.follow_contact(middle + duration, Duration::ZERO, ease));
        assert_eq!(pressure.position, pressure.pointer);
        Ok(())
    }

    #[test]
    fn test_theme_controls_light_matches_desktop_preview_drag() -> Result<()> {
        // -- Setup & Fixtures
        // Samples from desktop-preview.html updatePress, starting at 25%, 50%.
        let lighting = Tokens::default().controls.lighting;
        let travel = f32::from(lighting.press_light_travel.percent()) / 100.;
        let panel = lighting.panel_press_offset / lighting.press_offset;
        for (width, height, strength, left, right, down) in [
            (100., 40., 1., 0.3598832, 0.1460261, 0.6681878),
            (384., 463., panel, 0.3024144, 0.1982584, 0.54766655),
            (18., 18., 1., 0.42189175, 0.09890806, 0.6681878),
        ] {
            let direction = SurfaceLight::default();
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(width), px(height)));
            let mut press = PressVisual {
                amount: 1.,
                position: point(px(width * 0.25), px(height * 0.5)),
                pressed_at: Some(Instant::now()),
            };

            // -- Exec & Check
            for (cursor, expected) in [
                ([0.25, 0.5], [left, 0.5]),
                ([0.5, 0.5], [0.25, 0.5]),
                ([0.75, 0.25], [right, down]),
            ] {
                press.position = point(px(width * cursor[0]), px(height * cursor[1]));
                let reflected = press.light(&direction, bounds, cursor, travel * strength);
                for (actual, target) in reflected.into_iter().zip(expected) {
                    assert!(
                        (actual - target).abs() < 0.00001,
                        "{width} px face at {cursor:?}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_theme_controls_light_follows_tilt_until_release() -> Result<()> {
        // -- Setup & Fixtures
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(40.)));
        let direction = SurfaceLight::default();
        let mut press = PressVisual {
            amount: 1.,
            position: point(px(35.), px(40.)),
            pressed_at: Some(Instant::now()),
        };

        // -- Exec
        let left = press.light(&direction, bounds, [0.25, 0.5], 0.5);
        press.position = point(px(85.), px(30.));
        let cursor = [0.75, 0.25];
        let dragged = press.light(&direction, bounds, cursor, 0.5);
        press.amount = 0.;
        let released = press.light(&direction, bounds, cursor, 0.5);

        // -- Check
        assert!(left[0] > 0.25 && left[0] < 0.375);
        assert_eq!(left[1], 0.5);
        assert!(dragged[0] > 0.125 && dragged[0] < 0.25);
        assert!(dragged[1] > 0.5 && dragged[1] < 0.625);
        assert_eq!(released, cursor);
        Ok(())
    }

    #[test]
    fn test_theme_controls_press_content_offset_carries_every_item_with_the_face() -> Result<()> {
        // -- Setup & Fixtures
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(150.), px(30.)));
        let depth = 4.;
        let sink = 1.5;
        let centre = PressVisual {
            amount: 1.,
            position: bounds.center(),
            pressed_at: None,
        };
        let corner = PressVisual {
            amount: 1.,
            position: bounds.origin,
            pressed_at: None,
        };
        let resting = PressVisual {
            amount: 0.,
            position: bounds.center(),
            pressed_at: None,
        };

        // -- Exec & Check
        // The face moves toward the pointer, and the contents follow it by
        // the same amount.
        assert_eq!(
            corner.content_offset(bounds, depth, sink),
            point(px(-2.), px(-0.5))
        );
        // A press in the middle still moves the contents, because they dip
        // into the contact shadow.
        assert_eq!(
            centre.content_offset(bounds, depth, sink),
            point(px(0.), px(1.5))
        );
        // The contents move with the face, so the parts of a control stay
        // together, and the dip is the only extra move.
        let face = corner.recessed(bounds, depth);
        assert_eq!(
            face.center() - bounds.center(),
            corner.content_offset(bounds, depth, sink) - point(px(0.), px(sink))
        );
        // A control at rest keeps its contents where they are.
        assert_eq!(
            resting.content_offset(bounds, depth, sink),
            Point::default()
        );

        Ok(())
    }

    #[test]
    fn test_theme_controls_press_content_offset_scales_with_the_press() -> Result<()> {
        // -- Setup & Fixtures
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(150.), px(30.)));
        let depth = 4.;
        let sink = 1.5;
        let half = PressVisual {
            amount: 0.5,
            position: bounds.origin,
            pressed_at: None,
        };

        // -- Exec & Check
        assert_eq!(
            half.content_offset(bounds, depth, sink),
            point(px(-1.), px(-0.25))
        );

        Ok(())
    }

    #[test]
    fn test_theme_controls_press_position_tracks_and_clamps_the_pointer() -> Result<()> {
        // -- Setup & Fixtures
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(40.)));

        // -- Exec & Check
        assert_eq!(
            press_position(bounds, point(px(35.), px(50.))),
            [0.25, 0.75]
        );
        assert_eq!(press_position(bounds, point(px(130.), px(15.))), [1., 0.]);

        Ok(())
    }

    #[test]
    fn test_theme_controls_selection_slide_bounds_hug_the_current_segment() -> Result<()> {
        // -- Setup & Fixtures
        let slide = SelectionSlide {
            from: Bounds::new(point(px(4.), px(4.)), size(px(55.), px(28.))),
            to: Bounds::new(point(px(59.), px(4.)), size(px(79.), px(28.))),
            started: Instant::now(),
        };

        // -- Exec
        let middle = slide.bounds(0.5);

        // -- Check
        assert_eq!(slide.bounds(0.), slide.from);
        assert_eq!(middle.origin.x, px(31.5));
        assert_eq!(middle.size.width, px(67.));
        assert_eq!(slide.bounds(1.), slide.to);

        Ok(())
    }

    #[test]
    fn test_theme_controls_control_light_uses_a_stronger_share_on_the_top_bar() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec & Check
        assert!(tokens.clone().with_bar_lighting().control_light() > tokens.control_light());

        Ok(())
    }

    #[test]
    fn test_theme_controls_ghost_style_resting_has_no_fill_until_hover() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec
        let (resting, edge, ink) = ghost_style(ControlState::Resting, &tokens);
        let (hovered, _, _) = ghost_style(ControlState::Hovered, &tokens);
        let (pressed, _, _) = ghost_style(ControlState::Pressed, &tokens);

        // -- Check
        assert_eq!(resting.a, 0.);
        assert_eq!(edge, None);
        assert_eq!(to_color(ink), tokens.frost.text);
        assert!(hovered.a > 0.);
        assert_ne!(hovered, pressed);

        Ok(())
    }

    #[test]
    fn test_theme_controls_ghost_style_focused_changes_no_colour_and_selected_does() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let resting = ghost_style(ControlState::Resting, &tokens);

        // -- Exec
        let focused = ghost_style(ControlState::Focused, &tokens);
        let selected = ghost_style(ControlState::Selected, &tokens);

        // -- Check
        // Focus is the ring alone. Selection is the hug, its border, and
        // its ink, so the two never look alike.
        assert_eq!(focused, resting);
        assert_ne!(selected.0, focused.0);
        assert_ne!(selected.1, focused.1);
        assert_ne!(selected.2, focused.2);
        assert_eq!(to_color(selected.2), tokens.accent_ink);

        Ok(())
    }

    #[test]
    fn test_theme_controls_ghost_style_text_reads_in_every_enabled_state_on_frost() -> Result<()> {
        // -- Exec & Check
        for preferences in [
            Preferences::default(),
            Preferences {
                reduced_transparency: true,
                ..Preferences::default()
            },
            Preferences {
                high_contrast: true,
                ..Preferences::default()
            },
        ] {
            let tokens = Tokens::new(Default::default(), preferences);
            for state in [
                ControlState::Resting,
                ControlState::Hovered,
                ControlState::Focused,
                ControlState::Selected,
                ControlState::Pressed,
            ] {
                let (fill, _, ink) = ghost_style(state, &tokens);
                let ratio = to_color(ink).contrast_ratio(on_frost(fill, &tokens));
                assert!(ratio >= MIN_TEXT_CONTRAST, "{state:?}: {ratio:.2}");
            }
        }

        Ok(())
    }

    #[test]
    fn test_theme_controls_focus_rings_draws_each_shape_as_meniscus_says() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let accent = |percent| to_rgba(tokens.accent.with_opacity(Opacity::from_percent(percent)));
        let ring = |width, gap, percent| Ring {
            width,
            gap,
            color: accent(percent),
        };

        // -- Exec & Check
        // Section 8: a 2 px accent ring at 60% with a 3 px gap.
        assert_eq!(
            focus_rings(FocusShape::Rectangle, &tokens),
            [ring(2., 3., 60)]
        );
        // Section 4.2: a 2 px ring at 65% with a 3.5 px gap, plus a softer
        // 2 px ring at 18% with a 6 px gap.
        assert_eq!(
            focus_rings(FocusShape::Droplet, &tokens),
            [ring(2., 3.5, 65), ring(2., 6., 18)]
        );
        // Section 8: a 2 px halo at 22%, which starts at the input's edge.
        assert_eq!(focus_rings(FocusShape::Input, &tokens), [ring(2., 0., 22)]);

        Ok(())
    }

    #[test]
    fn test_theme_controls_ring_quads_pill_draws_rings_that_fit_their_bounds() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let rings = focus_rings(FocusShape::Droplet, &tokens);
        // A primary button: a pill 90 px wide and 28 px tall, whose radius
        // names far more than it has.
        let control = Bounds::new(point(px(40.), px(60.)), size(px(90.), px(28.)));
        let pill = crate::theme::materials::radius(MaterialType::Droplet, &tokens);
        assert!(pill > 28.);

        // -- Exec
        let quads = ring_quads(control.dilate(px(reach(&rings))), pill, &rings);

        // -- Check
        assert_eq!(quads.len(), 2);
        for (quad, ring) in quads.iter().zip(&rings) {
            // The ring stands its gap and width off the control.
            assert_eq!(quad.bounds, control.dilate(px(ring.gap + ring.width)));
            // Its outline has a size: a width, and a radius that fits. A
            // radius beyond half the height would draw nothing.
            assert!(quad.width > px(0.));
            assert_eq!(quad.radius, quad.bounds.size.height / 2.);
            assert!(quad.radius * 2. <= quad.bounds.size.width);
            assert!(quad.color.a > 0.);
        }

        Ok(())
    }

    #[test]
    fn test_theme_controls_ring_quads_rounded_rectangle_keeps_concentric_corners() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let rings = focus_rings(FocusShape::Rectangle, &tokens);
        let control = Bounds::new(point(px(0.), px(0.)), size(px(120.), px(28.)));

        // -- Exec
        let quads = ring_quads(control.dilate(px(reach(&rings))), 9., &rings);

        // -- Check
        // The ring's corner is the control's radius plus the ring's reach.
        let [quad] = quads.as_slice() else {
            return Err("a rounded rectangle should draw one ring".into());
        };
        assert_eq!(quad.radius, px(14.));
        assert_eq!(quad.bounds, control.dilate(px(5.)));

        Ok(())
    }

    #[test]
    fn test_theme_controls_wheel_motion_accumulates_reverses_and_clamps() -> Result<()> {
        // -- Setup & Fixtures
        let destination =
            |delta| WheelMotion::destination(px(-20.), Some(px(-60.)), px(delta), px(100.));

        // -- Exec & Check
        assert_eq!(destination(-15.), px(-75.));
        assert_eq!(destination(-90.), px(-100.));
        assert_eq!(destination(10.), px(-10.));
        assert_eq!(destination(50.), px(0.));
        Ok(())
    }

    #[test]
    fn test_theme_controls_scroll_shift_brings_a_hidden_span_into_view() -> Result<()> {
        // -- Exec & Check
        // Inside the view: nothing moves.
        assert_eq!(scroll_shift(110., 140., 100., 300.), None);
        // Below it: the contents move up until the span's bottom is in.
        assert_eq!(scroll_shift(290., 330., 100., 300.), Some(-30.));
        // Above it: they move down until its top is in.
        assert_eq!(scroll_shift(80., 120., 100., 300.), Some(20.));
        // Taller than the view: its top is what shows.
        assert_eq!(scroll_shift(150., 400., 100., 300.), Some(-50.));

        Ok(())
    }

    #[test]
    fn test_theme_controls_focus_room_holds_the_outermost_ring() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec & Check
        for shape in [
            FocusShape::Rectangle,
            FocusShape::Droplet,
            FocusShape::Input,
        ] {
            let room = focus_room(shape, &tokens);
            for ring in focus_rings(shape, &tokens) {
                assert!(room > ring.gap + ring.width, "{shape:?}");
            }
        }
        assert_eq!(focus_room(FocusShape::Rectangle, &tokens), 6.);
        assert_eq!(focus_room(FocusShape::Droplet, &tokens), 9.);

        Ok(())
    }

    #[test]
    fn test_theme_controls_ghost_style_high_contrast_draws_the_edge() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::new(
            Default::default(),
            Preferences {
                high_contrast: true,
                ..Preferences::default()
            },
        );

        // -- Exec
        let (_, edge, _) = ghost_style(ControlState::Resting, &tokens);

        // -- Check
        assert_eq!(edge, Some(to_rgba(tokens.fallbacks.edge)));

        Ok(())
    }

    #[test]
    fn test_theme_controls_segment_style_chosen_uses_its_own_highlight_and_ink() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec
        let (fill, edge, ink) = segment_style(true, &tokens);
        let (other, other_edge, other_ink) = segment_style(false, &tokens);

        // -- Check
        assert_eq!(to_color(fill), tokens.controls.segmented.chosen);
        assert_eq!(edge, None);
        assert_eq!(to_color(ink), tokens.controls.segmented.ink);
        assert!(to_color(ink).contrast_ratio(on_frost(fill, &tokens)) >= MIN_TEXT_CONTRAST);
        assert_eq!(other.a, 0.);
        assert_eq!(other_edge, None);
        assert_ne!(other_ink, ink);

        Ok(())
    }

    #[test]
    fn test_theme_controls_droplet_style_neutral_has_no_wash_and_the_accent_does() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec
        let neutral = droplet_style(Tone::Neutral, ControlState::Resting, &tokens);
        let accent = droplet_style(Tone::Accent, ControlState::Resting, &tokens);
        let danger = droplet_style(Tone::Danger, ControlState::Resting, &tokens);
        let hovered = droplet_style(Tone::Accent, ControlState::Hovered, &tokens);

        // -- Check
        // A neutral droplet is white glass, so its channels agree. A tinted
        // one leans toward its tone.
        assert_eq!(neutral.body_top.r, neutral.body_top.g);
        assert_eq!(neutral.body_top.g, neutral.body_top.b);
        assert!(accent.body_top.b > accent.body_top.r);
        assert!(danger.body_top.r > danger.body_top.b);
        // The hover raises the body and the sheen, not the ink.
        assert!(hovered.body_top.a > accent.body_top.a);
        assert!(hovered.sheen.a >= accent.sheen.a);
        assert_eq!(hovered.ink, accent.ink);
        // A tinted droplet's shine is its tone lightened toward white, never
        // plain white, so it keeps the tone's hue.
        assert!(accent.sheen.b > accent.sheen.r);
        assert!(danger.sheen.r > danger.sheen.b);
        assert_eq!(neutral.sheen.r, neutral.sheen.g);
        assert_eq!(neutral.sheen.g, neutral.sheen.b);
        // The label takes the tone's ink.
        assert_eq!(to_color(accent.ink), tokens.accent_ink);
        assert_eq!(to_color(danger.ink), tokens.colors.danger);
        assert_eq!(to_color(neutral.ink), tokens.colors.ink);

        Ok(())
    }

    #[test]
    fn test_theme_controls_droplet_style_ink_reads_on_every_tone_over_frost() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec & Check
        // The droplet's glass is thin, so the darkest backdrop shows through
        // its body. Every tone's ink must still read on it.
        for tone in [Tone::Neutral, Tone::Accent, Tone::Danger] {
            for state in [ControlState::Resting, ControlState::Hovered] {
                let style = droplet_style(tone, state, &tokens);
                let ink = to_color(style.ink);
                for body in [style.body_top, style.body_bottom] {
                    let ratio = ink.contrast_ratio(on_frost(body, &tokens));
                    assert!(ratio >= MIN_TEXT_CONTRAST, "{tone:?} {state:?}: {ratio:.2}");
                }
            }
        }

        Ok(())
    }

    #[test]
    fn test_theme_controls_level_at_reads_the_track_and_clamps() -> Result<()> {
        // -- Setup & Fixtures
        let bounds = Bounds::new(point(px(40.), px(10.)), size(px(100.), px(6.)));

        // -- Exec & Check
        assert_eq!(level_at(bounds, point(px(40.), px(13.)), 100), 0);
        assert_eq!(level_at(bounds, point(px(90.), px(13.)), 100), 50);
        assert_eq!(level_at(bounds, point(px(90.), px(13.)), 14), 7);
        assert_eq!(level_at(bounds, point(px(140.), px(13.)), 100), 100);
        // A pointer beside the track names its nearest end.
        assert_eq!(level_at(bounds, point(px(10.), px(13.)), 100), 0);
        assert_eq!(level_at(bounds, point(px(400.), px(13.)), 100), 100);

        Ok(())
    }

    #[test]
    fn test_theme_controls_switch_style_on_fills_the_track_and_moves_the_knob() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let Toggle { width, height, .. } = tokens.controls.toggle;

        // -- Exec
        let (on, off) = (switch_style(true, &tokens), switch_style(false, &tokens));

        // -- Check
        // Two signals: the accent fill and where the knob is.
        assert_eq!(to_color(on.track), tokens.accent);
        assert_ne!(on.track, off.track);
        assert!(on.knob_offset > off.knob_offset);
        for style in [on, off] {
            assert!(style.knob_offset >= 0.);
            assert!(style.knob_offset + style.knob_size <= width);
            assert!(style.knob_size < height);
        }
        // The track fits in a target.
        assert!(height <= tokens.controls.target);

        Ok(())
    }

    #[test]
    fn test_theme_controls_switch_style_solid_preferences_draw_a_solid_knob() -> Result<()> {
        // -- Exec & Check
        assert!(switch_style(true, &Tokens::default()).knob.a < 1.);
        for preferences in [
            Preferences {
                reduced_transparency: true,
                ..Preferences::default()
            },
            Preferences {
                high_contrast: true,
                ..Preferences::default()
            },
        ] {
            let tokens = Tokens::new(Default::default(), preferences);
            assert_eq!(switch_style(true, &tokens).knob.a, 1.);
        }

        Ok(())
    }
}

// endregion: --- Tests
