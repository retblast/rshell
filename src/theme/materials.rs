//! Meniscus material rendering.
//!
//! Pure state-to-style mapping plus GPUI elements for paper, ambient glass,
//! utility glass, frost, droplet, and button controls. Interaction states
//! (resting, hovered, focused, selected, pressed, disabled) are resolved to
//! colors by pure functions so they can be tested without a display. The
//! shapes that say what a control does are in `controls`.
//!
//! Transparency is decoration, never structure. Reduced-transparency,
//! high-contrast, and power-saving preferences resolve to solid colors while
//! keeping the same layout.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    Background, Bounds, Corners, Div, IntoElement, PathBuilder, Pixels, Point, RenderImage, Rgba,
    Role, Size, Stateful, Window, WindowBackgroundAppearance, canvas, div, linear_color_stop,
    linear_gradient, point, prelude::*, px,
};

use crate::theme::depth::{self, Card};
use crate::theme::meniscus::{Rim, Shadow};
use crate::theme::tokens::{SelectionToken, Shape};
use crate::theme::{Color, ControlState, MaterialType, Opacity, Tokens, controls};

/// The colour emoji family that UI text falls back to.
pub const EMOJI_FONT_FAMILY: &str = "Noto Color Emoji";

/// Set as a global once `EMOJI_FONT_FAMILY` is installed or loaded, so that
/// `ui_font` names only a fallback the text system has.
pub struct EmojiFallback;

impl gpui_kit::Global for EmojiFallback {}

/// The font every shell surface draws its text in.
///
/// It names `EMOJI_FONT_FAMILY` as a fallback once that family is available,
/// so that an emoji the UI font lacks comes from the colour font, before the
/// text system looks through the other installed fonts. GPUI keeps the
/// fallback only because the shell loads its own copy of the font
/// (`emoji_font::fallback_copy`).
pub fn ui_font(cx: &gpui_kit::App) -> gpui_kit::Font {
    static FALLBACKS: std::sync::LazyLock<gpui_kit::FontFallbacks> =
        std::sync::LazyLock::new(|| {
            gpui_kit::FontFallbacks::from_fonts(vec![EMOJI_FONT_FAMILY.to_owned()])
        });
    let mut font = gpui_kit::font(gpui_kit::component::Theme::global(cx).font_family.clone());
    font.features = tabular_numbers();
    font.fallbacks = cx.has_global::<EmojiFallback>().then(|| FALLBACKS.clone());
    font
}

pub fn tabular_numbers() -> gpui_kit::FontFeatures {
    static FEATURES: std::sync::LazyLock<gpui_kit::FontFeatures> = std::sync::LazyLock::new(|| {
        gpui_kit::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
    });
    FEATURES.clone()
}

/// Convert a theme `Color` into a GPUI `Rgba` (0..1 components).
pub fn to_rgba(color: Color) -> Rgba {
    Rgba {
        r: color.red as f32 / 255.0,
        g: color.green as f32 / 255.0,
        b: color.blue as f32 / 255.0,
        a: color.alpha as f32 / 255.0,
    }
}

/// Convert a GPUI `Rgba` back into a theme `Color`.
#[cfg(test)]
pub fn to_color(rgba: Rgba) -> Color {
    Color::new(
        (rgba.r * 255.0).round() as u8,
        (rgba.g * 255.0).round() as u8,
        (rgba.b * 255.0).round() as u8,
        (rgba.a * 255.0).round() as u8,
    )
}

/// Linearly blend `base` toward `target` by `factor` (0..1).
pub(crate) fn blend_toward(base: Rgba, target: Rgba, factor: f32) -> Rgba {
    Rgba {
        r: base.r + (target.r - base.r) * factor,
        g: base.g + (target.g - base.g) * factor,
        b: base.b + (target.b - base.b) * factor,
        a: base.a + (target.a - base.a) * factor,
    }
}

/// Pure resolution of a control's colors for a given interaction state and
/// material. Returns (background, optional border, text).
///
/// The tokens already hold each material's fill for the preferences, solid
/// or translucent and raised for contrast, so this only applies the state.
///
/// A selection is the hug on any material: its fill, its accent border, and
/// the accent ink. Keyboard focus changes no colour here. It is the ring
/// that [`controls::focus_ring`] draws outside the control.
pub fn resolve_style(
    state: ControlState,
    kind: MaterialType,
    tokens: &Tokens,
) -> (Rgba, Option<Rgba>, Rgba) {
    if state == ControlState::Selected {
        let SelectionToken { fill, border, text } = tokens.selection;
        let border = if tokens.preferences().high_contrast {
            tokens.accent_ink
        } else {
            border
        };
        return (to_rgba(fill), Some(to_rgba(border)), to_rgba(text));
    }
    let base = tokens.material(kind);
    let background = state.fill(base.background, tokens.accent);
    let border = if tokens.preferences().high_contrast {
        Some(if kind == MaterialType::Droplet {
            tokens.accent_ink
        } else {
            tokens.fallbacks.edge
        })
    } else {
        base.border
    };
    let text = if state == ControlState::Disabled {
        base.text.mix(Color::white(), 0.35)
    } else {
        base.text
    };
    (to_rgba(background), border.map(to_rgba), to_rgba(text))
}

/// Corner radius for a material.
pub fn radius(kind: MaterialType, tokens: &Tokens) -> f32 {
    match tokens.material(kind).shape {
        Shape::Rounded => tokens.material(kind).radius,
        Shape::Pill => 9999.0,
    }
}

/// Opaque paper for sustained reading or typing. Meniscus §2.2.
pub fn paper_card(tokens: &Tokens) -> Div {
    let paper = tokens.meniscus().paper;
    let (fill, edge, ink) = resolve_style(ControlState::Resting, MaterialType::Paper, tokens);
    div()
        .bg(fill)
        .border_1()
        .border_color(edge.unwrap_or_else(|| to_rgba(paper.edge)))
        .rounded(px(radius(MaterialType::Paper, tokens)))
        .shadow(vec![
            controls::shadow_layer(paper.shadow.key),
            controls::shadow_layer(paper.shadow.contact),
        ])
        .text_color(ink)
}

/// Build a Utility control whose complete subtree is pressed by the shared
/// projective surface wrapper.
pub(crate) fn projective_control(
    id: impl Into<gpui_kit::ElementId>,
    tokens: &Tokens,
    state: ControlState,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let kind = MaterialType::Utility;
    let (background, edge, ink) = resolve_style(state, kind, tokens);
    let (hovered, _, _) = resolve_style(ControlState::Hovered, kind, tokens);
    let (pressed, _, _) = resolve_style(ControlState::Pressed, kind, tokens);
    let selected = state == ControlState::Selected;
    let radius = if selected || tokens.draws_on_bar() {
        tokens.radii.chip
    } else {
        radius(kind, tokens)
    };
    let background = if tokens.draws_on_bar() && !tokens.preferences().high_contrast && !selected {
        Rgba {
            a: 0.,
            ..background
        }
    } else {
        background
    };
    let control = div()
        .id(id)
        .role(Role::Button)
        .relative()
        .h(px(tokens.controls.target))
        .px_2()
        .flex()
        .items_center()
        .flex_shrink_0()
        .rounded(px(radius))
        .text_color(ink)
        .text_size(px(if tokens.draws_on_bar() { 13. } else { 12. }))
        .border_1()
        .border_color(edge.unwrap_or(background))
        .focusable()
        .tab_index(0)
        .when(selected, |control| {
            control.font_weight(gpui_kit::FontWeight::BOLD)
        })
        .when(state == ControlState::Disabled, |control| {
            control.bg(background)
        });
    let control = control.when(state != ControlState::Disabled, |control| {
        let faces = if selected {
            [background; 3]
        } else {
            [background, hovered, pressed]
        };
        controls::control_face_projective(control, radius, tokens, faces)
    });
    controls::focus_ring(control, radius, tokens)
}

/// The bar's chrome background: ambient glass, with preference fallbacks.
pub fn bar_background(tokens: &Tokens) -> Rgba {
    resolve_style(ControlState::Resting, MaterialType::Ambient, tokens).0
}

/// The bar's hairline bottom edge.
pub fn bar_edge(tokens: &Tokens) -> Rgba {
    if tokens.preferences().high_contrast {
        to_rgba(tokens.fallbacks.edge)
    } else {
        to_rgba(tokens.hairline)
    }
}

/// The accent in use, opaque: accent marks. A control's keyboard focus is
/// [`controls::focus_ring`], and a text input's is [`controls::field`].
pub fn focus_color(tokens: &Tokens) -> Rgba {
    to_rgba(tokens.focus.color)
}

/// The primary and secondary inks on the bar's glass. Each is its designed
/// glass ink where that reads on the glass over what is behind it, and the
/// darkest ink where it does not, so the glass can stay thin.
pub fn bar_inks(tokens: &Tokens) -> (Rgba, Rgba) {
    (to_rgba(tokens.text.glass), to_rgba(tokens.text.glass_2))
}

/// The frost tint and its primary and secondary inks. The tint is raised
/// until the primary ink reads. The secondary ink is the designed one where
/// that reads on the frost, and the primary ink where it does not.
pub fn frost_palette(tokens: &Tokens) -> (Rgba, Rgba, Rgba) {
    (
        to_rgba(tokens.frost.background),
        to_rgba(tokens.colors.ink),
        to_rgba(tokens.text.frost_2),
    )
}

/// The dark frost tint and the light ink on it, for tooltips. The tint is
/// raised until the ink reads over the lightest backdrop. §2.3
pub fn dark_frost_palette(tokens: &Tokens) -> (Rgba, Rgba) {
    (
        to_rgba(tokens.dark_frost.background),
        to_rgba(tokens.dark_frost.text),
    )
}

/// The two 1 px lines of a rim: the dark one along a surface's edge and the
/// light one just inside it. High contrast draws one solid `edge` instead
/// (§2.4).
pub fn rim_lines(rim: Rim, edge: Color, tokens: &Tokens) -> (Rgba, Option<Rgba>) {
    if tokens.preferences().high_contrast {
        return (to_rgba(edge), None);
    }
    (to_rgba(rim.dark), Some(to_rgba(rim.light)))
}

/// The rim of an outer panel. The reflection gain is relative to the
/// original 22% reflection used by a frost surface.
pub fn panel_rim_lines(rim: Rim, edge: Color, tokens: &Tokens) -> (Rgba, Option<Rgba>) {
    let (dark, light) = rim_lines(rim, edge, tokens);
    let gain = f32::from(tokens.controls.lighting.panel_rim.percent()) / 22.;
    (
        dark,
        light.map(|light| Rgba {
            a: (light.a * gain).min(1.),
            ..light
        }),
    )
}

/// The inner rim catches light from the supplied direction (§4.1).
fn rim_gloss(light: Rgba, dark: Rgba, angle: f32) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(light, 0.),
        linear_color_stop(dark, 1.),
    )
}

/// Keep the reflection inside the tint and let the outside line recede (§2.3).
fn soften_rim((dark, light): (Rgba, Rgba)) -> (Rgba, Rgba) {
    (
        Rgba {
            a: dark.a * 0.5,
            ..dark
        },
        Rgba {
            a: light.a * 0.85,
            ..light
        },
    )
}

/// The normalized position of the highlight at the upper-left edge.
const REST_LIGHT: [f32; 2] = [0.15, 0.];

pub(super) fn light_angle([x, y]: [f32; 2]) -> f32 {
    (0.5 - y).atan2(0.5 - x).to_degrees() + 90.
}

#[derive(Clone, Default)]
pub(crate) struct SurfaceLight {
    rim_reach: Option<f32>,
    incident: Rc<Cell<Option<IncidentLight>>>,
    motion: Rc<Cell<Option<LightMove>>>,
    visibility: Rc<Cell<Option<(controls::HoverFade, Duration)>>>,
    halo_visibility: Rc<Cell<Option<(controls::HoverFade, Duration)>>>,
}

#[derive(Clone, Copy)]
struct IncidentLight {
    start: Instant,
    aim: [f32; 2],
}

#[derive(Clone, Copy)]
struct LightMove {
    from: [f32; 2],
    to: [f32; 2],
    start: Instant,
    duration: Duration,
}

impl LightMove {
    fn position(self, now: Instant) -> [f32; 2] {
        if self.duration.is_zero() {
            return self.to;
        }
        let t =
            (now.duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32()).min(1.);
        let eased = 1. - (1. - t).powi(3);
        std::array::from_fn(|axis| self.from[axis] + (self.to[axis] - self.from[axis]) * eased)
    }
}

impl SurfaceLight {
    /// Anchor the incoming light once per press, even while the pointer moves.
    pub(super) fn incident(&self, start: Instant, aim: [f32; 2]) -> [f32; 2] {
        if let Some(previous) = self.incident.get()
            && previous.start == start
        {
            return previous.aim;
        }
        self.incident.set(Some(IncidentLight { start, aim }));
        aim
    }

    pub(crate) fn with_rim_reach(mut self, reach: f32) -> Self {
        self.rim_reach = Some(reach);
        self
    }

    /// Follow the cursor sampled on the surface's output without taking input.
    pub(crate) fn follow_output(
        &self,
        card: Bounds<Pixels>,
        pointer: Option<Point<Pixels>>,
        tokens: &Tokens,
        window: &mut Window,
    ) {
        if tokens.preferences().reduced_motion || tokens.preferences().high_contrast {
            self.motion.set(None);
        } else if let Some(pointer) = pointer {
            self.aim_at(card, pointer, tokens.motion.durations.micro, window);
        } else {
            self.aim(REST_LIGHT, tokens.motion.durations.hero, window);
        }
    }

    /// A passive surface shines only while its output pointer is over it.
    pub(crate) fn follow_hover(
        &self,
        card: Bounds<Pixels>,
        pointer: Option<Point<Pixels>>,
        tokens: &Tokens,
        window: &mut Window,
    ) {
        let pointer = pointer.filter(|pointer| card.contains(pointer));
        let duration = if tokens.preferences().reduced_motion {
            tokens.motion.reduced
        } else {
            tokens.motion.durations.micro
        };
        self.set_visible(pointer.is_some(), duration, window);
        self.follow_output(card, pointer, tokens, window);
    }

    fn set_visible(&self, visible: bool, duration: Duration, window: &mut Window) {
        fade_visibility(&self.visibility, visible, duration, window);
    }

    pub(super) fn opacity(&self, window: &mut Window) -> f32 {
        visibility_amount(self.visibility.get(), 1., window)
    }

    fn aim_at(
        &self,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        duration: Duration,
        window: &mut Window,
    ) {
        let offset = position - bounds.origin;
        let x = f32::from(offset.x) / f32::from(bounds.size.width.max(px(1.)));
        let y = f32::from(offset.y) / f32::from(bounds.size.height.max(px(1.)));
        self.aim([x.clamp(0., 1.), y.clamp(0., 1.)], duration, window);
    }

    fn aim(&self, target: [f32; 2], duration: Duration, window: &mut Window) {
        self.aim_from(REST_LIGHT, target, duration, window);
    }

    pub(super) fn aim_from(
        &self,
        rest: [f32; 2],
        target: [f32; 2],
        duration: Duration,
        window: &mut Window,
    ) {
        let now = Instant::now();
        let previous = self.motion.get();
        if previous.map_or(rest, |motion| motion.to) == target {
            return;
        }
        let from = previous.map_or(rest, |motion| motion.position(now));
        self.motion.set(Some(LightMove {
            from,
            to: target,
            start: now,
            duration,
        }));
        window.refresh();
    }

    pub(super) fn position(&self, window: &mut Window) -> [f32; 2] {
        self.position_from(REST_LIGHT, window)
    }

    pub(super) fn position_from(&self, rest: [f32; 2], window: &mut Window) -> [f32; 2] {
        let Some(motion) = self.motion.get() else {
            return rest;
        };
        let now = Instant::now();
        if now.duration_since(motion.start) < motion.duration {
            window.request_animation_frame();
        }
        motion.position(now)
    }

    pub(crate) fn rim(&self, radius: f32, light: Rgba, dark: Rgba) -> impl IntoElement + use<> {
        drawn_surface_rim(radius, light, dark, self.clone())
    }

    pub(crate) fn halo(&self, radius: f32, tokens: &Tokens) -> Option<impl IntoElement + use<>> {
        let halo = CursorHalo::from_tokens(tokens)?;
        let direction = self.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let card = Card {
                        left: 0.,
                        top: 0.,
                        width: f32::from(bounds.size.width),
                        height: f32::from(bounds.size.height),
                        radius,
                        pointer: None,
                    };
                    let position = direction.position(window);
                    halo.paint(card, bounds.origin, &direction, position, window);
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(crate) fn track(
        &self,
        element: Stateful<Div>,
        bounds: Bounds<Pixels>,
        tokens: &Tokens,
    ) -> Stateful<Div> {
        if tokens.preferences().reduced_motion || tokens.preferences().high_contrast {
            self.motion.set(None);
            return element;
        }
        let moving = self.clone();
        let leaving = self.clone();
        let follow = tokens.motion.durations.micro;
        let settle = tokens.motion.durations.hero;
        let has_halo = CursorHalo::from_tokens(tokens).is_some();
        element
            .on_mouse_move(move |event, window, _| {
                moving.aim_at(bounds, event.position, follow, window);
            })
            .on_hover(move |hovered, window, _| {
                if has_halo {
                    let duration = if *hovered { follow } else { settle };
                    fade_visibility(&leaving.halo_visibility, *hovered, duration, window);
                }
                if !*hovered {
                    leaving.aim(REST_LIGHT, settle, window);
                }
            })
    }
}

fn fade_visibility(
    state: &Cell<Option<(controls::HoverFade, Duration)>>,
    visible: bool,
    duration: Duration,
    window: &mut Window,
) {
    let now = Instant::now();
    let target = if visible { 1. } else { 0. };
    let previous = state.get();
    if previous.is_some_and(|(previous, _)| previous.target() == target) {
        return;
    }
    let from = previous.map_or(0., |(fade, duration)| fade.amount(now, duration));
    state.set(Some((
        controls::HoverFade::new(from, target, now),
        duration,
    )));
    window.refresh();
}

fn visibility_amount(
    state: Option<(controls::HoverFade, Duration)>,
    default: f32,
    window: &mut Window,
) -> f32 {
    let Some((fade, duration)) = state else {
        return default;
    };
    let amount = fade.amount(Instant::now(), duration);
    if amount != fade.target() {
        window.request_animation_frame();
    }
    amount
}

pub(crate) fn surface_rim(radius: f32, light: Rgba, dark: Rgba) -> impl IntoElement {
    drawn_surface_rim(radius, light, dark, SurfaceLight::default())
}

/// Keep the bright reflection on the upper bevel and sides of a raised row.
pub(super) fn raised_rim(row: Stateful<Div>, radius: f32, tokens: &Tokens) -> Stateful<Div> {
    let rim = tokens.meniscus().frost.rim;
    let light = to_rgba(rim.light);
    let dark = to_rgba(rim.dark);
    let well = tokens
        .ambient
        .background
        .with_opacity(tokens.controls.lighting.level_well);
    let (dark, light_edge) = soften_rim((dark, light));
    let row = row.bg(to_rgba(well)).child(surface_rim(
        radius,
        Rgba {
            a: light_edge.a * 0.3,
            ..light_edge
        },
        dark,
    ));
    let lighting = tokens.controls.lighting;
    let gain = f32::from(lighting.nested_rim.percent()) / 100.;
    lit_edge(
        row,
        tokens,
        true,
        None,
        move |bounds, direction, opacity, window, cx| {
            let position = direction.position(window);
            if opacity <= 0. {
                return;
            }
            let outline = rounded_outline(bounds, radius);
            let light = Rgba {
                a: light.a * gain * opacity * controls::rim_light_scale(window, cx),
                ..light
            };
            RimLight {
                origin: bounds.origin,
                center: [
                    f32::from(bounds.size.width) * position[0],
                    f32::from(bounds.size.height) * position[1],
                ],
                reach: lighting.rim_light_reach,
                color: light,
            }
            .paint(&outline, 1., window);
        },
    )
}

type LightTarget = Rc<RefCell<Option<(Bounds<Pixels>, SurfaceLight)>>>;

/// A slider listens on its full hit area while the projected thumb paints
/// the reflection. Each instance links only its own bounds and light.
#[derive(Clone, Default)]
pub(super) struct ThumbLight(LightTarget);

impl ThumbLight {
    pub(super) fn track(self, slider: Stateful<Div>, tokens: &Tokens) -> Stateful<Div> {
        let reduced = tokens.preferences().reduced_motion;
        let follow = tokens.motion.durations.micro;
        let fade = if reduced {
            tokens.motion.reduced
        } else {
            follow
        };
        let settle = tokens.motion.durations.hero;
        let moving = self.clone();
        slider
            .when(!reduced, |slider| {
                slider.on_mouse_move(move |event, window, _| {
                    if let Some((bounds, light)) = moving.0.borrow().as_ref() {
                        light.aim_from(
                            THUMB_REST,
                            thumb_aim(*bounds, event.position),
                            follow,
                            window,
                        );
                    }
                })
            })
            .on_hover(move |over, window, _| {
                if let Some((_, light)) = self.0.borrow().as_ref() {
                    light.set_visible(*over, fade, window);
                    if !*over && !reduced {
                        light.aim_from(THUMB_REST, THUMB_REST, settle, window);
                    }
                }
            })
    }
}

pub(super) const THUMB_REST: [f32; 2] = [0.28; 2];

fn thumb_aim(bounds: Bounds<Pixels>, pointer: Point<Pixels>) -> [f32; 2] {
    let diameter = f32::from(bounds.size.width).max(1.);
    let offset = pointer - bounds.center();
    let dx = f32::from(offset.x) / diameter;
    let dy = f32::from(offset.y) / diameter;
    let influence = (1. - dx.abs()).max(0.);
    // The reference moves the highlight four percentage points per px
    // on the default 18 px thumb. Scale that travel with the thumb.
    let target = [0.5 + dx * 0.72, 0.5 + dy];
    std::array::from_fn(|axis| {
        THUMB_REST[axis] + (target[axis].clamp(0.28, 0.72) - THUMB_REST[axis]) * influence
    })
}

pub(super) fn lit_edge(
    element: Stateful<Div>,
    tokens: &Tokens,
    hover_only: bool,
    thumb: Option<ThumbLight>,
    paint: impl Fn(Bounds<Pixels>, &SurfaceLight, f32, &mut Window, &mut gpui_kit::App) + 'static,
) -> Stateful<Div> {
    let preferences = tokens.preferences();
    if preferences.high_contrast {
        return element;
    }
    let external = thumb.is_some();
    let link = thumb.unwrap_or_default().0;
    let moving = link.clone();
    let leaving = link.clone();
    let follow = tokens.motion.durations.micro;
    let settle = tokens.motion.durations.hero;
    let fade = if preferences.reduced_motion {
        tokens.motion.reduced
    } else {
        follow
    };
    let edge = canvas(
        move |bounds, window, _| {
            window.with_global_id("lit-edge".into(), |id, window| {
                window.with_element_state(id, |state: Option<SurfaceLight>, _| {
                    let state = state.unwrap_or_default();
                    if preferences.reduced_motion {
                        state.motion.set(None);
                    }
                    link.replace(Some((bounds, state.clone())));
                    (state.clone(), state)
                })
            })
        },
        move |bounds, direction, window, cx| {
            let opacity = if hover_only && direction.visibility.get().is_none() {
                0.
            } else {
                direction.opacity(window)
            };
            paint(bounds, &direction, opacity, window, cx);
        },
    )
    .absolute()
    .inset_0();
    if external {
        return element.child(edge);
    }
    element.child(
        div()
            .id("reflection-target")
            .absolute()
            .inset_0()
            .when(!preferences.reduced_motion, |target| {
                target.on_mouse_move(move |event, window, _| {
                    if let Some((bounds, light)) = moving.borrow().as_ref() {
                        light.aim_at(*bounds, event.position, follow, window);
                    }
                })
            })
            .on_hover(move |hovered, window, _| {
                if let Some((_, light)) = leaving.borrow().as_ref() {
                    if hover_only {
                        light.set_visible(*hovered, fade, window);
                    }
                    if !*hovered && !preferences.reduced_motion {
                        light.aim(REST_LIGHT, settle, window);
                    }
                }
            })
            .child(edge),
    )
}

fn rounded_outline(bounds: Bounds<Pixels>, radius: f32) -> depth::Outline {
    Card {
        left: 0.,
        top: 0.,
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
        radius,
        pointer: None,
    }
    .outline()
}

fn drawn_surface_rim(
    radius: f32,
    light: Rgba,
    dark: Rgba,
    direction: SurfaceLight,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let position = direction.position(window);
            let light = Rgba {
                a: light.a * controls::rim_light_scale(window, cx),
                ..light
            };
            let outline = rounded_outline(bounds, radius);
            if let Some(reach) = direction.rim_reach {
                RimLight {
                    origin: bounds.origin,
                    center: [
                        f32::from(bounds.size.width) * position[0],
                        f32::from(bounds.size.height) * position[1],
                    ],
                    reach,
                    color: light,
                }
                .paint(&outline, 1., window);
                return;
            }
            let points: Vec<_> = depth::inset(&outline, 0.5)
                .into_iter()
                .map(|[x, y]| bounds.origin + point(px(x), px(y)))
                .collect();
            let mut path = PathBuilder::stroke(px(1.));
            path.add_polygon(&points, true);
            if let Ok(path) = path.build() {
                window.paint_path(path, rim_gloss(light, dark, light_angle(position)));
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn outline_points(
    origin: gpui_kit::Point<Pixels>,
    outline: &[[f32; 2]],
) -> Vec<gpui_kit::Point<Pixels>> {
    outline
        .iter()
        .map(|&[x, y]| origin + point(px(x), px(y)))
        .collect()
}

fn outline_path(
    origin: gpui_kit::Point<Pixels>,
    outline: &[[f32; 2]],
    mut path: PathBuilder,
) -> gpui_kit::Result<gpui_kit::Path<Pixels>> {
    path.add_polygon(&outline_points(origin, outline), true);
    path.build()
}

struct RimLight {
    origin: Point<Pixels>,
    center: [f32; 2],
    reach: f32,
    color: Rgba,
}

impl RimLight {
    /// Follow the outline continuously through the sides, corners, and nub.
    /// Batch strips by brightness so a long edge needs only a few paint calls.
    fn paint(&self, outline: &[[f32; 2]], width: f32, window: &mut Window) {
        const LEVELS: usize = 10;
        if self.reach <= 0. || self.color.a <= 0. {
            return;
        }
        let inset = depth::inset(outline, width);
        let mut paths: [Option<gpui_kit::Path<Pixels>>; LEVELS] = std::array::from_fn(|_| None);
        let point_at =
            |a: [f32; 2], b: [f32; 2], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        for (index, &a) in outline.iter().enumerate() {
            let next = (index + 1) % outline.len();
            let b = outline[next];
            let pieces = ((b[0] - a[0]).hypot(b[1] - a[1]) / 6.).ceil().max(1.) as usize;
            for piece in 0..pieces {
                let from = piece as f32 / pieces as f32;
                let to = (piece + 1) as f32 / pieces as f32;
                let [x, y] = point_at(a, b, (from + to) / 2.);
                let distance = (x - self.center[0]).hypot(y - self.center[1]);
                let amount = (1. - distance / self.reach).max(0.).powi(2);
                let level = (amount * LEVELS as f32).round() as usize;
                if level == 0 {
                    continue;
                }
                let inner = |t| point_at(inset[index], inset[next], t);
                let polygon = [
                    point_at(a, b, from),
                    point_at(a, b, to),
                    inner(to),
                    inner(from),
                ];
                let polygon = polygon.map(|[x, y]| self.origin + point(px(x), px(y)));
                // Every strip is already a quad. Avoid a general polygon
                // tessellation pass for each light level on every frame.
                let [a, b, c, d] = polygon;
                let path = paths[level - 1].get_or_insert_with(|| gpui_kit::Path::new(a));
                let fill = point(0., 1.);
                path.push_triangle((a, b, c), (fill, fill, fill));
                path.push_triangle((a, c, d), (fill, fill, fill));
            }
        }
        for (index, path) in paths.into_iter().enumerate() {
            if let Some(path) = path {
                window.paint_path(
                    path,
                    Rgba {
                        a: self.color.a * (index + 1) as f32 / LEVELS as f32,
                        ..self.color
                    },
                );
            }
        }
    }
}

fn paint_tint(
    window: &mut Window,
    origin: gpui_kit::Point<Pixels>,
    outline: &[[f32; 2]],
    tint: Rgba,
    band: Option<f32>,
) {
    if let Some(band) = band {
        // Overlap the tints so the antialiasing at an inset cannot leave a seam.
        let mut previous_alpha = 0.;
        for step in 0..=3 {
            let inset = depth::inset(outline, band * 0.5 * step as f32);
            if let Ok(path) = outline_path(origin, &inset, PathBuilder::fill()) {
                let target_alpha = tint.a * (step as f32 + 16.) / 19.;
                let alpha = (target_alpha - previous_alpha) / (1. - previous_alpha);
                window.paint_path(path, Rgba { a: alpha, ..tint });
                previous_alpha = target_alpha;
            }
        }
    } else if let Ok(path) = outline_path(origin, outline, PathBuilder::fill()) {
        window.paint_path(path, tint);
    }
}

/// A rounded box of `fill` with a rim along its edge, for a surface that
/// casts no shadow of its own. The box fills its parent, and `content` sits
/// inside the rim.
pub fn rimmed(
    fill: Rgba,
    radius: f32,
    (dark, light): (Rgba, Option<Rgba>),
    direction: SurfaceLight,
    edge_band: Option<f32>,
    refraction: Option<Arc<RenderImage>>,
    content: impl IntoElement,
) -> gpui_kit::Div {
    let (dark, light) = match (edge_band, light) {
        (Some(_), Some(light)) => {
            let (dark, light) = soften_rim((dark, light));
            (dark, Some(light))
        }
        _ => (dark, light),
    };
    let painted = edge_band.is_some() || refraction.is_some();
    div()
        .size_full()
        .relative()
        .rounded(px(radius))
        .when(!painted, |surface| surface.bg(fill))
        .border_1()
        .border_color(dark)
        .children(refraction.map(refraction_layer))
        .children(painted.then(|| {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let card = Card {
                        left: 0.,
                        top: 0.,
                        width: f32::from(bounds.size.width),
                        height: f32::from(bounds.size.height),
                        radius,
                        pointer: None,
                    };
                    paint_tint(window, bounds.origin, &card.outline(), fill, edge_band);
                },
            )
            .absolute()
            .inset_0()
            .size_full()
        }))
        .children(light.map(|light| drawn_surface_rim(radius, light, dark, direction)))
        .child(content)
}

pub(crate) fn refraction_layer(image: Arc<RenderImage>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_refraction(window, bounds, image),
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn paint_refraction(window: &mut Window, bounds: Bounds<Pixels>, image: Arc<RenderImage>) {
    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
}

#[derive(Clone, Copy)]
struct CursorHalo {
    opacity: Opacity,
    radius: f32,
}

impl CursorHalo {
    fn from_tokens(tokens: &Tokens) -> Option<Self> {
        let preferences = tokens.preferences();
        let lighting = tokens.controls.lighting;
        (preferences.cursor_halo
            && !preferences.reduced_motion
            && !preferences.high_contrast
            && !preferences.reduced_transparency
            && lighting.cursor_halo_radius > 0.)
            .then_some(Self {
                opacity: lighting.cursor_halo,
                radius: lighting.cursor_halo_radius,
            })
    }

    fn paint(
        self,
        card: Card,
        origin: Point<Pixels>,
        direction: &SurfaceLight,
        position: [f32; 2],
        window: &mut Window,
    ) {
        let strength = if direction.visibility.get().is_some() {
            direction.opacity(window)
        } else {
            visibility_amount(direction.halo_visibility.get(), 0., window)
        };
        if strength == 0. || card.width <= 0. || card.height <= 0. {
            return;
        }
        paint_soft_light(
            window,
            Bounds::new(
                origin + point(px(card.left), px(card.top)),
                gpui_kit::size(px(card.width), px(card.height)),
            ),
            card.radius,
            position,
            [self.radius; 2],
            Rgba {
                a: f32::from(self.opacity.percent()) / 100. * strength,
                ..to_rgba(Color::white())
            },
        );
    }
}

/// Paint one soft reflection clipped to the rounded face.
pub(super) fn paint_soft_light(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    radius: f32,
    position: [f32; 2],
    reach: [f32; 2],
    color: Rgba,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if color.a <= 0. || width <= 0. || height <= 0. || reach[0] <= 0. || reach[1] <= 0. {
        return;
    }
    let light = Background::radial_light(color, position, [reach[0] / width, reach[1] / height]);
    let corner = radius.min(width.min(height) / 2.);
    window.paint_quad(gpui_kit::fill(bounds, light).corner_radii(px(corner)));
}

/// The depth of one frost card: its two-stage shadow, its tint, its inner
/// and outer rims, and its nub. §2.3
///
/// A view keeps one for its card and draws [`FrostDepth::element`] behind the
/// card's content, on a surface that is larger than the card by the shadow's
/// [`depth::Margin`]. It holds the image of the shadow between frames.
#[derive(Default)]
pub struct FrostDepth {
    pub(crate) light: SurfaceLight,
    shadow: Option<CachedShadow>,
}

struct CachedShadow {
    key: ShadowKey,
    lifetime: Arc<()>,
    image: Rc<RefCell<Option<Arc<RenderImage>>>>,
}

/// What a shadow's image was drawn from.
#[derive(PartialEq)]
struct ShadowKey {
    card: Card,
    size: [u32; 2],
    scale: f32,
    layers: [(f32, f32, Color); 2],
}

impl FrostDepth {
    /// A passive surface starts dark until it receives an output pointer.
    pub(crate) fn passive() -> Self {
        let depth = Self::default();
        depth.light.visibility.set(Some((
            controls::HoverFade::new(0., 0., Instant::now()),
            Duration::ZERO,
        )));
        depth
    }

    /// The element that draws `card` on a surface of `surface` px: the
    /// shadow around it and the frost tint with a soft reflection inside
    /// its outline. The element fills its parent, which must be the surface.
    ///
    /// The shadow and reflection stay under reduced transparency. High
    /// contrast uses a solid 1 px edge (§2.4).
    pub fn element<V: 'static>(
        &mut self,
        geometry: (Card, Size<Pixels>),
        tokens: &Tokens,
        window: &mut Window,
        press: Option<Rc<Cell<controls::PressVisual>>>,
        refraction: Option<Arc<RenderImage>>,
        cx: &mut gpui_kit::Context<V>,
    ) -> impl IntoElement + use<V> {
        let (card, surface) = geometry;
        let frost = tokens.meniscus().frost;
        let outline = card.outline();
        let shadow = self.shadow(card, surface, frost.shadow, window, cx);
        let (tint, _, _) = frost_palette(tokens);
        let high_contrast = tokens.preferences().high_contrast;
        let feather_edge =
            !high_contrast && !tokens.preferences().reduced_transparency && tint.a < 1.;
        let band = tokens
            .meniscus()
            .droplet
            .rim_light
            .width
            .min(card.radius / 4.);
        let edge = to_rgba(tokens.fallbacks.edge);
        let light = to_rgba(frost.rim.light);
        let direction = self.light.clone();
        let gain = f32::from(tokens.controls.lighting.panel_rim.percent()) / 100.;
        let accent_mix = f32::from(tokens.meniscus().glass.accent_mix.percent()) / 100.;
        let wash = to_rgba(
            Color::white()
                .mix(tokens.accent, accent_mix)
                .with_opacity(tokens.controls.lighting.panel_wash),
        );
        let halo = CursorHalo::from_tokens(tokens);
        let sink = if tokens.preferences().reduced_motion {
            0.
        } else {
            tokens.controls.lighting.panel_press_offset
        };

        let lighting = tokens.controls.lighting;
        let light_travel = f32::from(lighting.press_light_travel.percent()) / 100.
            * (sink / lighting.press_offset.max(sink).max(1.));
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let visual = press
                    .as_ref()
                    .map_or_else(controls::PressVisual::default, |press| press.get());
                let outline = outline.as_slice();
                if let Some(shadow) = shadow {
                    let _ =
                        window.paint_image(bounds, bounds, Corners::default(), shadow, 0, false);
                }
                if let Some(image) = refraction {
                    paint_refraction(window, bounds, image);
                }
                paint_tint(
                    window,
                    bounds.origin,
                    outline,
                    tint,
                    feather_edge.then_some(band),
                );
                if high_contrast {
                    if let Ok(path) = outline_path(
                        bounds.origin,
                        &depth::inset(outline, 0.5),
                        PathBuilder::stroke(px(1.)),
                    ) {
                        window.paint_path(path, edge);
                    }
                } else {
                    if let Ok(path) = outline_path(bounds.origin, outline, PathBuilder::fill()) {
                        window.paint_path(
                            path,
                            rim_gloss(wash, Rgba { a: 0., ..wash }, light_angle(REST_LIGHT)),
                        );
                    }
                    let position = direction.position(window);
                    let position = if light_travel > 0. {
                        visual.light(
                            &direction,
                            Bounds::new(
                                bounds.origin + point(px(card.left), px(card.top)),
                                gpui_kit::size(px(card.width), px(card.height)),
                            ),
                            position,
                            light_travel,
                        )
                    } else {
                        position
                    };
                    if let Some(halo) = halo {
                        halo.paint(card, bounds.origin, &direction, position, window);
                    }
                    let opacity = direction.opacity(window);
                    if opacity == 0. {
                        return;
                    }
                    let light = Rgba {
                        a: light.a * controls::rim_light_scale(window, cx) * gain * opacity,
                        ..light
                    };
                    let mut rim = RimLight {
                        origin: bounds.origin,
                        center: [
                            card.left + card.width * position[0],
                            card.top + card.height * position[1],
                        ],
                        reach: lighting.rim_light_reach,
                        color: light,
                    };
                    // The narrowest band carries the strongest reflection.
                    for step in 1..=3 {
                        rim.paint(outline, band * step as f32, window);
                        rim.color.a *= 0.5;
                    }
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }

    /// The image of the shadow `card` casts on its surface, drawn again only
    /// when the card, the surface, the scale, or the shadow tokens change.
    /// `None` when the surface leaves the card no room for one.
    fn shadow<V: 'static>(
        &mut self,
        card: Card,
        surface: Size<Pixels>,
        shadow: Shadow,
        window: &mut Window,
        cx: &mut gpui_kit::Context<V>,
    ) -> Option<Arc<RenderImage>> {
        let (wide, tall) = (f32::from(surface.width), f32::from(surface.height));
        let room = card.left > 0.
            || card.top > 0.
            || card.left + card.width < wide
            || card.top + card.height < tall;
        let scale = window.scale_factor();
        let size = [wide, tall].map(|side| (side * scale).ceil().max(0.) as u32);
        if !room || size.contains(&0) {
            self.forget(window);
            return None;
        }
        let key = ShadowKey {
            card,
            size,
            scale,
            layers: [shadow.key, shadow.contact].map(|layer| (layer.sigma, layer.y, layer.color)),
        };
        if let Some(cached) = &self.shadow
            && cached.key == key
        {
            return cached.image.borrow().clone();
        }
        self.forget(window);
        // Blur and convert pixels on a worker. A resize or close drops the
        // cache slot, so a late result cannot replace a newer shadow.
        let image = Rc::new(RefCell::new(None));
        let slot = Rc::downgrade(&image);
        let cached = CachedShadow {
            key,
            image,
            lifetime: Arc::new(()),
        };
        let lifetime = Arc::downgrade(&cached.lifetime);
        let job = cx.background_executor().spawn(async move {
            let needed = || lifetime.strong_count() != 0;
            let mut pixels = depth::shadow_pixels(&card.outline(), size, scale, &shadow, needed)?;
            for row in pixels.chunks_exact_mut(size[0] as usize * 4) {
                needed().then_some(())?;
                for pixel in row.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
            image::RgbaImage::from_raw(size[0], size[1], pixels)
                .map(|pixels| Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
        });
        cx.spawn(async move |view, cx| {
            if let Some(result) = job.await
                && let Some(slot) = slot.upgrade()
            {
                *slot.borrow_mut() = Some(result);
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        self.shadow = Some(cached);
        None
    }

    /// Release the image of a shadow that is no longer drawn.
    fn forget(&mut self, window: &mut Window) {
        if let Some(cached) = self.shadow.take()
            && let Some(image) = cached.image.borrow_mut().take()
        {
            let _ = window.drop_image(image);
        }
    }
}

/// Use the same corner radius for the frost panel and its compositor blur.
pub fn set_frost_backdrop(window: &mut gpui_kit::Window, tokens: &Tokens) {
    window.set_client_corner_radii(px(radius(MaterialType::Frost, tokens)).into());
    window.set_background_appearance(glass_window_background(tokens));
}

/// The compositor background treatment for a glass surface.
pub fn glass_window_background(tokens: &Tokens) -> WindowBackgroundAppearance {
    if tokens.preferences().power_saver
        || tokens.preferences().reduced_transparency
        || tokens.preferences().high_contrast
    {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Blurred
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use crate::theme::Backdrop;
    use crate::theme::Preferences;
    use crate::theme::color::MIN_TEXT_CONTRAST;

    #[test]
    fn test_theme_materials_thumb_aim_follows_the_moving_thumb() -> Result<()> {
        // -- Setup & Fixtures
        let center = point(px(110.), px(30.));
        let bounds = Bounds::centered_at(center, gpui_kit::size(px(18.), px(18.)));

        // -- Exec & Check
        for (offset, expected) in [
            (point(px(-18.), px(0.)), THUMB_REST),
            (point(px(-4.5), px(-9.)), [0.31, 0.28]),
            (point(px(0.), px(0.)), [0.5, 0.5]),
            (point(px(4.5), px(9.)), [0.58, 0.61]),
            (point(px(18.), px(0.)), THUMB_REST),
        ] {
            let actual = thumb_aim(bounds, center + offset);
            for (value, target) in actual.into_iter().zip(expected) {
                assert!((value - target).abs() < 0.00001, "Offset {offset:?}");
            }
        }
        let moved = Bounds::centered_at(center + point(px(100.), px(0.)), bounds.size);
        assert_eq!(thumb_aim(moved, center), THUMB_REST);
        Ok(())
    }

    #[test]
    fn test_theme_materials_frost_palette_secondary_ink_falls_back_where_it_would_not_read()
    -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let over_white = tokens.over(Backdrop::solid(Color::white()));

        // -- Exec
        let (tint, ink, secondary) = frost_palette(&tokens);
        let (_, _, designed) = frost_palette(&over_white);

        // -- Check
        // Over an unknown backdrop the frost stays thin and the secondary
        // text takes the primary ink. Over white it keeps its own.
        assert!(tint.a < 0.7);
        assert_eq!(to_color(ink), Color::from_rgb(0x2E, 0x34, 0x36));
        assert_eq!(to_color(secondary), Color::from_rgb(0x2E, 0x34, 0x36));
        assert_eq!(to_color(designed), Color::from_rgb(0x65, 0x67, 0x69));
        for behind in [Color::black(), Color::white()] {
            let shown = to_color(tint).over(behind);
            for color in [ink, secondary] {
                assert!(to_color(color).contrast_ratio(shown) >= MIN_TEXT_CONTRAST);
            }
        }

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_resting_uses_base_colors() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec
        let (bg, border, text) = resolve_style(ControlState::Resting, MaterialType::Paper, &tokens);

        // -- Check
        assert_eq!(bg, to_rgba(tokens.paper.background));
        assert_eq!(
            border,
            Some(to_rgba(
                tokens.paper.border.ok_or("Should have a paper border")?
            ))
        );
        assert_eq!(text, to_rgba(tokens.paper.text));

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_focused_keeps_the_resting_border() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let (_, resting, _) = resolve_style(ControlState::Resting, MaterialType::Utility, &tokens);

        // -- Exec
        let (_, border, _) = resolve_style(ControlState::Focused, MaterialType::Utility, &tokens);

        // -- Check
        // Focus is a ring outside the control, never a border change.
        assert_eq!(border, resting);
        assert_ne!(border, Some(to_rgba(tokens.focus.color)));

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_selected_draws_the_hug_on_any_material() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec & Check
        for kind in [MaterialType::Utility, MaterialType::Frost] {
            let selected = resolve_style(ControlState::Selected, kind, &tokens);
            assert_eq!(
                selected,
                (
                    to_rgba(tokens.selection.fill),
                    Some(to_rgba(tokens.selection.border)),
                    to_rgba(tokens.selection.text),
                )
            );
            // Selection never looks like focus, or like any other state.
            for state in [
                ControlState::Resting,
                ControlState::Hovered,
                ControlState::Focused,
                ControlState::Pressed,
                ControlState::Disabled,
            ] {
                let other = resolve_style(state, kind, &tokens);
                assert_ne!(selected.0, other.0, "{state:?} fill");
                assert_ne!(selected.1, other.1, "{state:?} border");
                assert_ne!(selected.2, other.2, "{state:?} text");
            }
        }

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_selected_high_contrast_borders_in_accent_ink()
    -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::new(
            Default::default(),
            Preferences {
                high_contrast: true,
                ..Preferences::default()
            },
        );

        // -- Exec
        let (fill, border, text) =
            resolve_style(ControlState::Selected, MaterialType::Utility, &tokens);

        // -- Check
        assert_eq!(border, Some(to_rgba(tokens.accent_ink)));
        assert_eq!(fill.a, 1.);
        assert!(to_color(text).contrast_ratio(to_color(fill)) >= MIN_TEXT_CONTRAST);

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_disabled_lightens_and_mutes_text() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let (rest_bg, rest_text) = {
            let (bg, _, text) = resolve_style(ControlState::Resting, MaterialType::Paper, &tokens);
            (bg, text)
        };

        // -- Exec
        let (dis_bg, _, dis_text) =
            resolve_style(ControlState::Disabled, MaterialType::Paper, &tokens);

        // -- Check
        assert!(dis_bg.r >= rest_bg.r && dis_bg.g >= rest_bg.g && dis_bg.b >= rest_bg.b);
        assert!(
            dis_text.r >= rest_text.r && dis_text.g >= rest_text.g && dis_text.b >= rest_text.b
        );

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_pressed_darkens_background() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let (rest_bg, _, _) = resolve_style(ControlState::Resting, MaterialType::Paper, &tokens);

        // -- Exec
        let (pres_bg, _, _) = resolve_style(ControlState::Pressed, MaterialType::Paper, &tokens);

        // -- Check
        assert!(pres_bg.r <= rest_bg.r && pres_bg.g <= rest_bg.g && pres_bg.b <= rest_bg.b);

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_reduced_transparency_draws_solid_fills() -> Result<()> {
        // -- Setup & Fixtures
        let mut tokens = Tokens::default();
        tokens.set_preferences(Preferences {
            reduced_transparency: true,
            ..Preferences::default()
        });

        // -- Exec
        let (ambient, _, _) = resolve_style(ControlState::Resting, MaterialType::Ambient, &tokens);
        let (utility, _, _) = resolve_style(ControlState::Resting, MaterialType::Utility, &tokens);
        let (frost, _, _) = resolve_style(ControlState::Resting, MaterialType::Frost, &tokens);

        // -- Check
        // Glass is lifted by its tint for #6E7274; the others read as they are.
        assert_eq!(to_color(ambient), tokens.ambient.background);
        assert_eq!(to_color(utility), tokens.fallbacks.utility);
        assert_eq!(to_color(frost), tokens.fallbacks.frost);
        for fill in [ambient, utility, frost] {
            assert_eq!(fill.a, 1.0);
        }

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_power_saver_keeps_tint_and_asks_for_no_blur() -> Result<()>
    {
        // -- Setup & Fixtures
        let mut tokens = Tokens::default();
        tokens.set_preferences(Preferences {
            power_saver: true,
            ..Preferences::default()
        });

        // -- Exec
        let (ambient, _, _) = resolve_style(ControlState::Resting, MaterialType::Ambient, &tokens);

        // -- Check
        assert_eq!(ambient.a, tokens.ambient.background.alpha as f32 / 255.0);
        assert_eq!(
            (ambient.r * 255.0).round() as u8,
            tokens.ambient.background.red
        );
        assert_eq!(
            glass_window_background(&tokens),
            WindowBackgroundAppearance::Transparent
        );

        Ok(())
    }

    #[test]
    fn test_theme_materials_glass_window_background_default_asks_for_blur() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec & Check
        assert_eq!(
            glass_window_background(&tokens),
            WindowBackgroundAppearance::Blurred
        );

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_high_contrast_uses_dark_edge() -> Result<()> {
        // -- Setup & Fixtures
        let mut tokens = Tokens::default();
        tokens.set_preferences(Preferences {
            high_contrast: true,
            ..Preferences::default()
        });

        // -- Exec
        let (_, border, _) = resolve_style(ControlState::Resting, MaterialType::Paper, &tokens);

        // -- Check
        assert_eq!(border, Some(to_rgba(tokens.fallbacks.edge)));

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_paper_contrast_meets_minimum_in_enabled_states()
    -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();

        // -- Exec & Check
        for state in [
            ControlState::Resting,
            ControlState::Hovered,
            ControlState::Focused,
            ControlState::Pressed,
        ] {
            let (bg, _, text) = resolve_style(state, MaterialType::Paper, &tokens);
            assert!(
                to_color(text).contrast_ratio(to_color(bg)) >= MIN_TEXT_CONTRAST,
                "paper text must stay readable in state {state:?}"
            );
        }

        Ok(())
    }

    #[test]
    fn test_theme_materials_resolve_style_disabled_text_is_muted_but_still_present() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let (rest_bg, _, rest_text) =
            resolve_style(ControlState::Resting, MaterialType::Paper, &tokens);

        // -- Exec
        let (dis_bg, _, dis_text) =
            resolve_style(ControlState::Disabled, MaterialType::Paper, &tokens);

        // -- Check
        assert!(
            to_color(dis_text).contrast_ratio(to_color(dis_bg))
                < to_color(rest_text).contrast_ratio(to_color(rest_bg))
        );

        Ok(())
    }

    #[test]
    fn test_theme_materials_bar_inks_fall_back_to_the_darkest_ink_where_glass_ink_would_not_read()
    -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::default();
        let over_white = tokens.over(Backdrop::solid(Color::white()));
        let tint = bar_background(&tokens);
        assert!(tint.a < 0.7);

        // -- Exec
        let (primary, secondary) = bar_inks(&tokens);
        let designed = bar_inks(&over_white);

        // -- Check
        // Over an unknown backdrop the glass stays thin and its text takes
        // the darkest ink. Over white it keeps the designed glass inks.
        assert_eq!(to_color(primary), Color::from_rgb(0x2E, 0x34, 0x36));
        assert_eq!(to_color(secondary), Color::from_rgb(0x2E, 0x34, 0x36));
        assert_eq!(to_color(designed.0), Color::from_rgb(0x4B, 0x50, 0x52));
        assert_eq!(to_color(designed.1), Color::from_rgb(0x6E, 0x72, 0x74));
        let shown = to_color(tint).over(Color::black());
        for ink in [primary, secondary] {
            assert!(to_color(ink).contrast_ratio(shown) >= MIN_TEXT_CONTRAST);
        }

        Ok(())
    }

    #[test]
    fn test_theme_materials_bar_inks_read_on_every_solid_fallback() -> Result<()> {
        // -- Exec & Check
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
            let (primary, secondary) = bar_inks(&tokens);
            let fill = to_color(bar_background(&tokens));
            assert_eq!(fill.alpha, 255);
            for ink in [primary, secondary] {
                assert!(to_color(ink).contrast_ratio(fill) >= MIN_TEXT_CONTRAST);
            }
        }

        Ok(())
    }

    #[test]
    fn test_theme_materials_tokens_built_in_droplet_text_readable_on_accent_wash() -> Result<()> {
        // -- Exec
        let tokens = Tokens::default();

        // -- Check
        assert!(
            tokens
                .droplet
                .text
                .contrast_ratio(tokens.droplet.background)
                >= 4.5
        );

        Ok(())
    }
}

// endregion: --- Tests
