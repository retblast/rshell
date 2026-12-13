//! The Meniscus token set: every value rshell takes from the design language.
//!
//! `docs/design/meniscus/meniscus-design-language.md` is the specification.
//! Each value's comment names its section and provenance as the document
//! gives it: *(rcodE)* values were built and checked in the editor mocks,
//! *(new)* values are the document's untried proposals, and *(new, rshell)*
//! values are rshell's own. [`Meniscus::default`] is the built-in set, and
//! `tokens.toml` overrides it (see `manifest`).
//!
//! The set holds the token tables of sections 2 to 6. It leaves out three
//! kinds of value on purpose: the glass and frost blur and saturation, which
//! belong to the compositor (Hyprland's `decoration:blur`); the notebook tab,
//! which belongs to a component rshell does not draw yet; and the motion
//! studies of section 6.3, which are choreography for the motion sheet
//! rather than tokens.

use crate::theme::color::{Color, Opacity};
use crate::theme::contrast::Backdrop;
use crate::theme::motion::Motion;

/// The complete token set.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Meniscus {
    pub colors: Palette,
    pub glass: Glass,
    pub paper: Paper,
    pub frost: Frost,
    pub dark_frost: DarkFrost,
    pub osd: Osd,
    pub tooltip: Tooltip,
    pub droplet: Droplet,
    pub fallback: Fallbacks,
    pub radii: Radii,
    pub spacing: Spacing,
    pub controls: Controls,
    pub motion: Motion,

    /// What the contrast rule checks text against. §8 *(new, rshell)*
    pub contrast: Contrast,
}

/// What the contrast rule checks text against. §8 *(new, rshell)*
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Contrast {
    /// The least red, green, and blue assumed behind a surface whose
    /// backdrop rshell cannot know, `#000000`.
    pub darkest: Color,

    /// The greatest red, green, and blue assumed there, `#FFFFFF`.
    pub lightest: Color,

    /// Whether a surface with only the wallpaper behind it is checked
    /// against the wallpaper's colours there instead, `true`.
    pub measure_wallpaper: bool,
}

/// Colour roles. *(rcodE)* §5.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Palette {
    /// Paper, `#FFFEFC`.
    pub paper: Color,

    /// Inactive paper tab, `#EAE8E2`.
    pub paper_tab: Color,

    /// Empty or inactive paper areas, `#F5F3EF`.
    pub paper_empty: Color,

    /// Ink on paper, `#2E3436`.
    pub ink: Color,

    /// Secondary ink on paper, `#656769`.
    pub ink_2: Color,

    /// Tertiary ink on paper, `#939799`, for placeholders and disabled text.
    pub ink_3: Color,

    /// Ink on glass, `#4B5052`. §2.1
    pub ink_glass: Color,

    /// Secondary ink on glass, `#6E7274`. §2.1
    pub ink_glass_2: Color,

    /// Light ink for dark frost, `#FFFFFF`. *(new, rshell)*
    pub ink_inverse: Color,

    /// Accent, `#3584E4`.
    pub accent: Color,

    /// Accent ink, `#1A5FB4`.
    pub accent_ink: Color,

    /// Selection, `#D4E3F6`.
    pub selection: Color,

    /// Current line, `#F1F6FC`.
    pub current_line: Color,

    /// Danger ink, `#C01C28`.
    pub danger: Color,

    /// Danger wash, `#F8E3E4`.
    pub danger_wash: Color,

    /// Success ink, `#1B7D3B`.
    pub success: Color,

    /// Warning ink, `#9A5F10`.
    pub warning: Color,

    /// Terminal background, `#242424`.
    pub terminal: Color,

    /// Terminal text, `#E4E4E0`.
    pub terminal_text: Color,
}

/// Glass, the window background. *(rcodE)* §2.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Glass {
    /// Tint, `#FAFAF9`.
    pub tint: Color,

    /// Active accent in light glass and frost, before opacity (§5.1).
    pub accent_mix: Opacity,

    /// Tint opacity, 52%.
    pub opacity: Opacity,

    /// The utility layer's extra tint, `#ECEEF2`.
    pub utility_tint: Color,

    /// The utility layer's opacity over glass, 27%.
    pub utility_opacity: Opacity,

    /// Rim: inner 1 px white 70%, outer 1 px black 12%.
    pub rim: Rim,

    /// Edge between glass areas: white 55% beside black 7%.
    pub edge: Rim,

    /// The single hairline rshell draws under the bar and around panels,
    /// black 10%. *(new, rshell)*
    pub hairline: Color,
}

/// Paper, where work happens. *(rcodE)* §2.2
///
/// The fills are in [`Palette`] and the radius is [`Radii::container`].
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Paper {
    /// Edge, 1 px black 8%.
    pub edge: Color,

    /// Cool paper and a neutral edge for writable fields. §2.2
    pub field_fill: Color,
    pub field_edge: Color,
    pub field_inset: ShadowLayer,

    /// σ 16, y 10, black 26%, plus σ 3, y 1.5, black 20%.
    pub shadow: Shadow,
}

/// Frost, for surfaces that exist for seconds. *(rcodE)* §2.3
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Frost {
    /// Base tint, `#FDFFFD`.
    pub tint: Color,

    /// Tint opacity for menus, 50%.
    pub menu_opacity: Opacity,

    /// Tint opacity for popovers, 54%.
    pub popover_opacity: Opacity,

    /// Tint opacity for a see-through pane, 20%: the most frost the workspace
    /// drag pane keeps while transparency is allowed, so the window the
    /// compositor draws below it shows. Text on the pane sits on full frost.
    /// *(new, rshell)*
    pub see_through_opacity: Opacity,

    /// Rim: white 80% plus black 12%.
    pub rim: Rim,

    /// σ 16, y +12, black 20%, plus σ 3, y +2, black 16%.
    pub shadow: Shadow,

    /// Anchoring: the 22×9 nub of a popover opened from a control on an edge.
    pub nub: Nub,
}

/// The nub that points from an anchored popover at its control. *(rcodE)* §2.3
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Nub {
    /// The width along the popover's edge in px, 22.
    pub width: f32,

    /// How far the nub stands out of the edge in px, 9.
    pub height: f32,
}

/// Dark frost, for tooltips. *(rcodE)* §2.3
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct DarkFrost {
    /// Tint, `#2E3436`.
    pub tint: Color,

    /// Tint opacity, 90%.
    pub opacity: Opacity,

    /// Rim: white 18% plus black 35%.
    pub rim: Rim,
}

/// The on-screen display, a single-line frost pill under the bar. Its corner
/// radius is half its height (§3), and its material is frost. §7.1
/// *(new, rshell)*
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Osd {
    /// The pill's height, 40.
    pub height: f32,

    /// The space between the bar and the pill, 8, a spacing step. The
    /// notification card hangs as far under the bar.
    pub gap: f32,

    /// The padding at each end of the pill, 18, a spacing step.
    pub padding: f32,

    /// The space between the icon and the text, 8, a spacing step.
    pub icon_gap: f32,

    /// The widest the pill grows before its text ends in an ellipsis, 480.
    pub max_width: f32,
}

/// The tooltip, a single line on dark frost next to its trigger. Its
/// material is [`DarkFrost`], its radius [`Radii::chip`], and its motion
/// `motion.tooltip` (§7). *(new, rshell)*
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Tooltip {
    /// The tooltip's height, 30.
    pub height: f32,

    /// The space between the trigger's surface and the tooltip, 6, a spacing
    /// step.
    pub gap: f32,

    /// The padding at each end of the label, 12, a spacing step.
    pub padding: f32,

    /// The widest the tooltip grows before its label ends in an ellipsis, 360.
    pub max_width: f32,
}

/// The droplet, the one main action. §4
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Droplet {
    /// The body and accent wash flattened into one fill, `#CFE2F9`, until
    /// rshell draws the droplet's layers. *(new, rshell)*
    pub body: Color,

    /// Layer 1, the body: a white underlay at 40%. *(new)* §4.1
    pub underlay: Opacity,

    /// Layer 1, the body: a vertical white gradient, 94% → 58%. *(new)* §4.1
    ///
    /// The body is lighter than section 4.1's 88% → 52%, so that a tinted
    /// droplet keeps its ink readable over the darkest frost.
    pub gradient: Gradient,

    /// The body gradient on hover, 98% → 64%. *(new)* §4.1
    pub hover_gradient: Gradient,

    /// Layer 1, a tinted droplet's body: a vertical white gradient, 92% → 86%.
    ///
    /// A tinted droplet carries a tone's ink, and the thin body of a neutral
    /// droplet lets the darkest backdrop through until the ink no longer
    /// reads. *(new, rshell)*
    pub tinted_gradient: Gradient,

    /// A tinted droplet's body gradient on hover, 96% → 88%. *(new, rshell)*
    pub tinted_hover_gradient: Gradient,

    /// Layer 2, the accent wash: the accent at 16%. *(new)* §4.1
    ///
    /// Section 4.1 writes 24%, which is darker than the approved system-menu
    /// preview. The preview's 16% keeps accent ink at 4.5:1 or better on the
    /// body, so it is the value recorded here.
    pub wash: Opacity,

    /// The wash of the danger and success tones, 10%. The neutral tone has
    /// none. *(new)* §4.1
    ///
    /// Section 4.1 writes 14%. The danger ink is lighter than the accent ink,
    /// and at 14% its body over the darkest frost falls below 4.5:1, so D1's
    /// contrast rule lowers the wash to 10%.
    pub tone_wash: Opacity,

    /// The wash grows by 15% on hover, ×1.15. *(new)* §4.2
    pub hover_wash_scale: f32,

    /// Layer 3, the sheen. *(new)* §4.1
    pub sheen: Sheen,

    /// Layer 4, the glint. *(new)* §4.1
    pub glint: Glint,

    /// Layer 5, the caustic. *(new)* §4.1
    pub caustic: Caustic,

    /// Layer 6, the rim light. *(new)* §4.1
    pub rim_light: RimLight,

    /// Layer 7, the refraction edge. *(new)* §4.1
    pub refraction: Refraction,

    /// Layer 8: σ 6, y 5, black 15%, plus σ 1.5, y 1, black 13%. *(new)* §4.1
    pub shadow: Shadow,

    /// The pressed state. *(new)* §4.2
    pub pressed: Pressed,

    /// A disabled droplet's opacity, 50%. *(new)* §4.2
    pub disabled: Opacity,

    /// The two rings of keyboard focus. *(new)* §4.2
    pub focus: DropletFocus,

    /// Heights and the pill's least width. *(new)* §4.2
    pub sizes: DropletSizes,

    /// The label, its icon, and the loading spinner. *(new)* §4.1, §4.2
    pub label: DropletLabel,
}

/// A vertical gradient of white, top to bottom.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Gradient {
    pub top: Opacity,
    pub bottom: Opacity,
}

/// The droplet's sheen: the top half, inset 2 px, white 62% fading to 0,
/// 80% on hover. *(new)* §4.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Sheen {
    /// The inset from the body's edge in px.
    pub inset: f32,

    pub opacity: Opacity,
    pub hover: Opacity,
}

/// The droplet's glint: a small ellipse tilted −10°, about 27% across and
/// 30% down, radial white 95% → 0, 15% larger on hover. *(new)* §4.1, §4.2
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Glint {
    /// The centre across the body, as a fraction of its width.
    pub x: f32,

    /// The centre down the body, as a fraction of its height.
    pub y: f32,

    pub opacity: Opacity,

    /// The tilt in degrees.
    pub rotation: f32,

    /// The size on hover relative to rest, 1.15.
    pub hover_scale: f32,
}

/// The droplet's caustic: a bright crescent 3.4 px above the lower edge,
/// 1.8 px thick, white fading 0 → 90% → 0 along its length. *(new)* §4.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Caustic {
    /// The distance above the lower edge in px.
    pub offset: f32,

    /// The thickness in px.
    pub width: f32,

    /// The opacity at the middle of its length.
    pub opacity: Opacity,
}

/// The droplet's rim light: a 1.25 px stroke, white 98% at the top-left to
/// 28% at the bottom-right, plus an outer hairline black 13%. *(new)* §4.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct RimLight {
    /// The stroke width in px.
    pub width: f32,

    pub top: Opacity,
    pub bottom: Opacity,
    pub hairline: Color,
}

/// The droplet's refraction edge: a 1 px ring inset 1.75 px in the
/// accent-ink colour at 12%. *(new)* §4.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Refraction {
    /// The inset from the body's edge in px.
    pub inset: f32,

    pub opacity: Opacity,
}

/// A pressed droplet squashes to 104.5% wide and 93% tall about its bottom
/// centre, its wash grows ×1.6, its glint slides 1.5 px right and 2 px down,
/// and its shadow shrinks to σ 4, y 2, 10%. *(new)* §4.2
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Pressed {
    pub width: f32,
    pub height: f32,
    pub wash_scale: f32,

    /// The glint's slide right in px.
    pub glint_x: f32,

    /// The glint's slide down in px.
    pub glint_y: f32,

    pub shadow: ShadowLayer,
}

/// Droplet heights in px: L 40, M 32, S 24. Circles take the same heights.
/// *(new)* §4.2
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct DropletSizes {
    pub large: f32,
    pub medium: f32,
    pub small: f32,

    /// The least width of a large pill, 128.
    pub pill_min_width: f32,
}

/// A droplet's keyboard focus: a 2 px accent ring at 65% with a 3.5 px gap,
/// plus a softer 2 px ring at 18% with a 6 px gap. *(new)* §4.2
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct DropletFocus {
    /// The ring next to the droplet.
    pub ring: FocusRing,

    /// The softer ring outside it.
    pub halo: FocusRing,
}

/// A droplet's label: 13 px bold, a 16 px icon, an 8 px gap, and a 13 px
/// spinner arc of 1.8 px while loading. *(new)* §4.1, §4.2
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct DropletLabel {
    pub size: f32,
    pub icon: f32,
    pub gap: f32,
    pub spinner: f32,
    pub spinner_stroke: f32,
}

/// Solid surfaces for reduced transparency and high contrast. *(new)* §2.4
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Fallbacks {
    /// Solid glass, `#ECEEF2`.
    pub glass: Color,

    /// Solid utility glass, `#E6E9EE`.
    pub utility: Color,

    /// Solid frost, `#F6F8FB`.
    pub frost: Color,

    /// The high-contrast edge, 1 px `#2E3436`.
    pub edge: Color,
}

/// A rim or edge: a light line beside a dark one.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Rim {
    pub light: Color,
    pub dark: Color,
}

/// A two-layer shadow: a soft key shadow and a tight contact shadow.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Shadow {
    pub key: ShadowLayer,
    pub contact: ShadowLayer,
}

/// One shadow layer.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct ShadowLayer {
    /// The Gaussian blur σ in px.
    pub sigma: f32,

    /// The downward offset in px.
    pub y: f32,

    pub color: Color,
}

/// Corner radii in px. §3
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Radii {
    /// Chips and small controls, 8.
    pub chip: f32,

    /// Buttons, 10.
    pub button: f32,

    /// Fields, 11.
    pub field: f32,

    /// Control groups, 14.
    pub group: f32,

    /// Windows, pages, popovers, and dialogs, 16.
    pub container: f32,

    /// The least radius a concentric inner corner may take, 6. *(new, rshell)*
    pub minimum: f32,
}

/// Spacing in px. §5.3
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Spacing {
    /// The spacing steps: 4, 6, 8, 10, 12, 14, 18, 24.
    pub scale: [f32; 8],

    /// The padding inside a frost panel, 16. *(new, rshell)*
    pub panel_padding: f32,
}

/// The control shapes and the signal of each state. §3, §6.3, §7, §8
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Controls {
    /// The least height of a target, 28. §8
    pub target: f32,

    /// The selection hug. *(rcodE)* §6.3
    pub selection: Selection,

    /// The keyboard focus ring. §8
    pub focus: FocusRing,

    /// The keyboard focus of a text input. §8
    pub input_focus: InputFocus,

    /// The toggle. §3, §7
    pub toggle: Toggle,

    /// The segmented control. §3, §7
    pub segmented: Segmented,

    /// The slider. §3, §7
    pub slider: Slider,

    /// Press depth and the balance of light between rims and controls. §6.4, §7.1
    pub lighting: ControlLighting,
}

/// The shared lighting of a Meniscus surface and its controls. §6.4, §7.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct ControlLighting {
    pub press_shade: Opacity,
    pub press_offset: f32,
    /// The distance a control's contents dip into its contact shadow while
    /// the control is pressed, in px. §4.2, §6.4
    pub press_sink: f32,
    pub panel_press_shade: Opacity,
    pub panel_press_offset: f32,
    pub panel_wash: Opacity,

    /// Share of visible wallpaper detail beneath the frost tint (§7.2).
    pub panel_detail: Opacity,
    pub cursor_halo: Opacity,
    pub level_well: Opacity,
    pub cursor_halo_radius: f32,
    pub press_light_travel: Opacity,
    pub button_glow_white: Opacity,
    pub refraction_width: f32,
    pub refraction_shift: f32,
    pub refraction_opacity: Opacity,
    /// Reach of the localized pointer reflection on frost, in px. §6.4
    pub rim_light_reach: f32,
    pub panel_rim: Opacity,
    pub nested_rim: Opacity,
    pub button_share: Opacity,
    pub bar_button_share: Opacity,
}

/// A selection: one rounded rectangle at the chip radius, white 82% with an
/// accent border at 38%, that hugs the selected row. Its label turns bold
/// accent ink. *(rcodE)* §6.3 study 5
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Selection {
    /// Tint, `#FFFFFF`.
    pub tint: Color,

    /// Tint opacity, 82%.
    pub opacity: Opacity,

    /// The accent's opacity in the border, 38%.
    pub border: Opacity,
}

/// The keyboard focus ring of a rounded rectangle: a 2 px accent ring at 60%
/// with a 3 px gap. §8
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct FocusRing {
    /// The ring's width in px.
    pub width: f32,

    /// The gap between the control and its ring in px.
    pub gap: f32,

    /// The accent's opacity in the ring.
    pub opacity: Opacity,
}

/// Text input focus uses an accent border and a 2 px accent halo at 22%.
/// The halo starts at the field's edge. §7, §8
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct InputFocus {
    /// The ring's width in px.
    pub width: f32,

    /// The accent's opacity in the ring.
    pub opacity: Opacity,
}

/// A toggle: a pill track, filled with the accent when on, and a droplet
/// knob. §3, §7. The document gives the shape and not its size, so the sizes
/// are rshell's. *(new, rshell)*
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Toggle {
    /// The track's width, 36.
    pub width: f32,

    /// The track's height, 20.
    pub height: f32,

    /// The gap between the knob and the track's edge, 2.
    pub inset: f32,

    /// The track while off, black 10%.
    pub off: Color,
}

/// A segmented control with one sliding highlight. §3, §7.1
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Segmented {
    /// The padding between the group's edge and its segments.
    pub padding: f32,

    /// Group tint and selected face from the right-hand Meniscus comparison.
    pub track: Color,
    pub chosen: Color,
    pub ink: Color,
}

/// A slider: a pill track and a droplet thumb. §3, §7. The document gives
/// the shape and not its size, so the
/// sizes are rshell's. *(new, rshell)*
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Slider {
    /// The track's height, 6.
    pub track: f32,

    /// The thumb's diameter, 18.
    pub thumb: f32,

    /// The track while it is empty, black 10%.
    pub off: Color,

    /// How much black the bottom of the accent fill takes. §7.1
    pub fill_shade: Opacity,

    /// The white sheen along the top of the accent fill. §7.1
    pub fill_sheen: Opacity,

    /// The contact shadow under the entire level track. §7.1
    pub shadow: ShadowLayer,

    /// The thumb settles closer to the track during a press. §7.1
    pub pressed_thumb_shadow: ShadowLayer,

    /// The well's outer shadow. The desktop reference uses a 5 px CSS blur. §7.2
    pub well_shadow: ShadowLayer,

    /// Space above the well header in px. §7.2
    pub well_top: f32,

    /// Distance from each well edge to the track and header, in px. §7.2
    pub well_inset: f32,

    /// Extra padding inside a clickable well header, in px. §7.2
    pub header_inset: f32,

    /// Size of the well's semibold label, in px. §7.2
    pub label_size: f32,

    /// Accepted for existing token manifests.
    pub stretch: f32,
}

// region:    --- Defaults

impl Palette {
    /// Named choices in Settings. Meniscus §5.1 also permits custom sRGB.
    pub const ACCENTS: [(&str, Color); 8] = [
        ("Blue", Color::from_rgb(0x35, 0x84, 0xE4)),
        ("Teal", Color::from_rgb(0x00, 0x91, 0x92)),
        ("Green", Color::from_rgb(0x32, 0x96, 0x52)),
        ("Amber", Color::from_rgb(0xD5, 0x8D, 0x13)),
        ("Orange", Color::from_rgb(0xD0, 0x4C, 0x25)),
        ("Rose", Color::from_rgb(0xCE, 0x47, 0x74)),
        ("Violet", Color::from_rgb(0x85, 0x5C, 0xD6)),
        ("Slate", Color::from_rgb(0x60, 0x73, 0x86)),
    ];
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            paper: Color::from_rgb(0xFF, 0xFE, 0xFC),
            paper_tab: Color::from_rgb(0xEA, 0xE8, 0xE2),
            paper_empty: Color::from_rgb(0xF5, 0xF3, 0xEF),
            ink: Color::from_rgb(0x2E, 0x34, 0x36),
            ink_2: Color::from_rgb(0x65, 0x67, 0x69),
            ink_3: Color::from_rgb(0x93, 0x97, 0x99),
            ink_glass: Color::from_rgb(0x4B, 0x50, 0x52),
            ink_glass_2: Color::from_rgb(0x6E, 0x72, 0x74),
            ink_inverse: Color::white(),
            accent: Self::ACCENTS[0].1,
            accent_ink: Color::from_rgb(0x1A, 0x5F, 0xB4),
            selection: Color::from_rgb(0xD4, 0xE3, 0xF6),
            current_line: Color::from_rgb(0xF1, 0xF6, 0xFC),
            danger: Color::from_rgb(0xC0, 0x1C, 0x28),
            danger_wash: Color::from_rgb(0xF8, 0xE3, 0xE4),
            success: Color::from_rgb(0x1B, 0x7D, 0x3B),
            warning: Color::from_rgb(0x9A, 0x5F, 0x10),
            terminal: Color::from_rgb(0x24, 0x24, 0x24),
            terminal_text: Color::from_rgb(0xE4, 0xE4, 0xE0),
        }
    }
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            tint: Color::from_rgb(0xFA, 0xFA, 0xF9),
            accent_mix: Opacity::from_percent(8),
            opacity: Opacity::from_percent(52),
            utility_tint: Color::from_rgb(0xEC, 0xEE, 0xF2),
            utility_opacity: Opacity::from_percent(27),
            rim: Rim {
                light: white(70),
                dark: black(12),
            },
            edge: Rim {
                light: white(55),
                dark: black(7),
            },
            hairline: black(10),
        }
    }
}

impl Default for Paper {
    fn default() -> Self {
        Self {
            edge: black(8),
            field_fill: Color::from_rgb(0xF5, 0xF7, 0xFA),
            field_edge: Color::from_rgb(0x82, 0x90, 0x9C).with_opacity(Opacity::from_percent(45)),
            field_inset: ShadowLayer {
                sigma: 1.,
                y: 1.,
                color: black(8),
            },
            shadow: Shadow {
                key: ShadowLayer {
                    sigma: 16.,
                    y: 10.,
                    color: black(26),
                },
                contact: ShadowLayer {
                    sigma: 3.,
                    y: 1.5,
                    color: black(20),
                },
            },
        }
    }
}

impl Default for Frost {
    fn default() -> Self {
        Self {
            tint: Color::from_rgb(0xFD, 0xFF, 0xFD),
            menu_opacity: Opacity::from_percent(50),
            popover_opacity: Opacity::from_percent(54),
            see_through_opacity: Opacity::from_percent(20),
            rim: Rim {
                light: white(80),
                dark: black(12),
            },
            shadow: Shadow {
                key: ShadowLayer {
                    sigma: 16.,
                    y: 12.,
                    color: black(20),
                },
                contact: ShadowLayer {
                    sigma: 3.,
                    y: 2.,
                    color: black(16),
                },
            },
            nub: Nub {
                width: 22.,
                height: 9.,
            },
        }
    }
}

impl Default for DarkFrost {
    fn default() -> Self {
        Self {
            tint: Color::from_rgb(0x2E, 0x34, 0x36),
            opacity: Opacity::from_percent(90),
            rim: Rim {
                light: white(18),
                dark: black(35),
            },
        }
    }
}

impl Default for Osd {
    fn default() -> Self {
        Self {
            height: 40.,
            gap: 8.,
            padding: 18.,
            icon_gap: 8.,
            max_width: 480.,
        }
    }
}

impl Default for Tooltip {
    fn default() -> Self {
        Self {
            height: 30.,
            gap: 6.,
            padding: 12.,
            max_width: 360.,
        }
    }
}

impl Default for Droplet {
    fn default() -> Self {
        Self {
            body: Color::from_rgb(0xCF, 0xE2, 0xF9),
            underlay: Opacity::from_percent(40),
            gradient: Gradient {
                top: Opacity::from_percent(94),
                bottom: Opacity::from_percent(58),
            },
            hover_gradient: Gradient {
                top: Opacity::from_percent(98),
                bottom: Opacity::from_percent(64),
            },
            tinted_gradient: Gradient {
                top: Opacity::from_percent(92),
                bottom: Opacity::from_percent(86),
            },
            tinted_hover_gradient: Gradient {
                top: Opacity::from_percent(96),
                bottom: Opacity::from_percent(88),
            },
            wash: Opacity::from_percent(16),
            tone_wash: Opacity::from_percent(10),
            hover_wash_scale: 1.15,
            sheen: Sheen {
                inset: 2.,
                opacity: Opacity::from_percent(62),
                hover: Opacity::from_percent(80),
            },
            glint: Glint {
                x: 0.27,
                y: 0.30,
                opacity: Opacity::from_percent(95),
                rotation: -10.,
                hover_scale: 1.15,
            },
            caustic: Caustic {
                offset: 3.4,
                width: 1.8,
                opacity: Opacity::from_percent(90),
            },
            rim_light: RimLight {
                width: 1.25,
                top: Opacity::from_percent(98),
                bottom: Opacity::from_percent(28),
                hairline: black(13),
            },
            refraction: Refraction {
                inset: 1.75,
                opacity: Opacity::from_percent(12),
            },
            shadow: Shadow {
                key: ShadowLayer {
                    sigma: 3.,
                    y: 1.,
                    color: black(9),
                },
                contact: ShadowLayer {
                    sigma: 1.5,
                    y: 1.,
                    color: black(13),
                },
            },
            pressed: Pressed {
                width: 1.045,
                height: 0.93,
                wash_scale: 1.6,
                glint_x: 1.5,
                glint_y: 2.,
                shadow: ShadowLayer {
                    sigma: 2.5,
                    y: 0.5,
                    color: black(7),
                },
            },
            disabled: Opacity::from_percent(50),
            focus: DropletFocus {
                ring: FocusRing {
                    width: 2.,
                    gap: 3.5,
                    opacity: Opacity::from_percent(65),
                },
                halo: FocusRing {
                    width: 2.,
                    gap: 6.,
                    opacity: Opacity::from_percent(18),
                },
            },
            sizes: DropletSizes {
                large: 40.,
                medium: 32.,
                small: 24.,
                pill_min_width: 128.,
            },
            label: DropletLabel {
                size: 13.,
                icon: 16.,
                gap: 8.,
                spinner: 13.,
                spinner_stroke: 1.8,
            },
        }
    }
}

impl Contrast {
    /// The colours assumed behind a surface whose backdrop rshell cannot know.
    pub const fn backdrop(&self) -> Backdrop {
        Backdrop {
            darkest: self.darkest,
            lightest: self.lightest,
        }
    }
}

impl Default for Contrast {
    fn default() -> Self {
        let Backdrop { darkest, lightest } = Backdrop::default();
        Self {
            darkest,
            lightest,
            measure_wallpaper: true,
        }
    }
}

impl Default for Fallbacks {
    fn default() -> Self {
        Self {
            glass: Color::from_rgb(0xEC, 0xEE, 0xF2),
            utility: Color::from_rgb(0xE6, 0xE9, 0xEE),
            frost: Color::from_rgb(0xF6, 0xF8, 0xFB),
            edge: Color::from_rgb(0x2E, 0x34, 0x36),
        }
    }
}

impl Default for Radii {
    fn default() -> Self {
        Self {
            chip: 8.,
            button: 10.,
            field: 11.,
            group: 14.,
            container: 16.,
            minimum: 6.,
        }
    }
}

impl Default for Spacing {
    fn default() -> Self {
        Self {
            scale: [4., 6., 8., 10., 12., 14., 18., 24.],
            panel_padding: 16.,
        }
    }
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            target: 30.,
            selection: Selection {
                tint: Color::white(),
                opacity: Opacity::from_percent(82),
                border: Opacity::from_percent(38),
            },
            focus: FocusRing {
                width: 2.,
                gap: 3.,
                opacity: Opacity::from_percent(60),
            },
            input_focus: InputFocus {
                width: 2.,
                opacity: Opacity::from_percent(22),
            },
            toggle: Toggle {
                width: 36.,
                height: 20.,
                inset: 2.,
                off: black(10),
            },
            segmented: Segmented {
                padding: 4.,
                track: Color::new(0x23, 0x3B, 0x4C, 0x15),
                chosen: Color::new(0xF0, 0xF6, 0xF8, 0xD9),
                ink: Color::from_rgb(0x17, 0x3E, 0x59),
            },
            slider: Slider::default(),
            lighting: ControlLighting {
                press_shade: Opacity::from_percent(7),
                press_offset: 4.,
                press_sink: 1.5,
                panel_press_shade: Opacity::from_percent(2),
                panel_press_offset: 1.2,
                panel_wash: Opacity::from_percent(12),
                panel_detail: Opacity::from_percent(24),
                cursor_halo: Opacity::from_percent(10),
                level_well: Opacity::from_percent(24),
                cursor_halo_radius: 85.,
                press_light_travel: Opacity::from_percent(70),
                button_glow_white: Opacity::from_percent(85),
                refraction_width: 6.,
                refraction_shift: 3.,
                refraction_opacity: Opacity::from_percent(51),
                rim_light_reach: 125.,
                panel_rim: Opacity::from_percent(41),
                nested_rim: Opacity::from_percent(100),
                button_share: Opacity::from_percent(65),
                bar_button_share: Opacity::from_percent(100),
            },
        }
    }
}

impl Default for Slider {
    fn default() -> Self {
        Self {
            track: 6.,
            thumb: 18.,
            off: black(10),
            fill_shade: Opacity::from_percent(15),
            fill_sheen: Opacity::from_percent(45),
            shadow: ShadowLayer {
                sigma: 1.,
                y: 1.,
                color: Color::new(0x20, 0x36, 0x40, 0x3A),
            },
            pressed_thumb_shadow: ShadowLayer {
                sigma: 1.,
                y: 0.5,
                color: black(13),
            },
            well_shadow: ShadowLayer {
                sigma: 2.5,
                y: 2.,
                color: Color::new(0x25, 0x3B, 0x4B, 0x1C),
            },
            well_top: 7.,
            well_inset: 10.,
            header_inset: 3.,
            label_size: 14.,
            stretch: 1.18,
        }
    }
}

// endregion: --- Defaults

// region:    --- Radii

impl Radii {
    /// The radius of a corner inside a rounded container, by the concentric
    /// rule of section 3: the container's radius less the padding between
    /// them, at least [`Radii::minimum`] and at most the container's own.
    ///
    /// Inside a 14 px container with 6 px of padding that is 8 px. A frost
    /// panel's 16 px padding would leave nothing, so its contents take the
    /// minimum.
    pub fn concentric(&self, outer: f32, padding: f32) -> f32 {
        (outer - padding).max(self.minimum).min(outer)
    }
}

// endregion: --- Radii

// region:    --- Support

const fn white(percent: u8) -> Color {
    Color::white().with_opacity(Opacity::from_percent(percent))
}

const fn black(percent: u8) -> Color {
    Color::black().with_opacity(Opacity::from_percent(percent))
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    fn test_theme_meniscus_radii_concentric_subtracts_the_padding() -> Result<()> {
        // -- Setup & Fixtures
        let radii = Radii::default();

        // -- Exec & Check
        // Section 3's example: 14 outside, 6 padding, 8 inside.
        assert_eq!(radii.concentric(14., 6.), 8.);
        assert_eq!(radii.concentric(10., 2.), 8.);

        Ok(())
    }

    #[test]
    fn test_theme_meniscus_radii_concentric_clamps_to_the_minimum() -> Result<()> {
        // -- Setup & Fixtures
        let radii = Radii::default();

        // -- Exec & Check
        // A frost panel's 16 px padding would leave a negative radius.
        assert_eq!(radii.concentric(14., 16.), 6.);
        assert_eq!(radii.concentric(10., 4.), 6.);
        let sharp = Radii {
            minimum: 0.,
            ..radii
        };
        assert_eq!(sharp.concentric(14., 16.), 0.);

        Ok(())
    }

    #[test]
    fn test_theme_meniscus_radii_concentric_never_exceeds_the_container() -> Result<()> {
        // -- Setup & Fixtures
        let radii = Radii {
            minimum: 12.,
            ..Radii::default()
        };

        // -- Exec & Check
        assert_eq!(radii.concentric(8., 2.), 8.);
        assert_eq!(radii.concentric(14., 16.), 12.);

        Ok(())
    }
}

// endregion: --- Tests
