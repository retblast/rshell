//! Which backdrop each shell surface is checked against.
//!
//! The contrast rule raises a translucent tint until its text reads over the
//! worst colour behind it. Where rshell cannot know that colour it assumes
//! black to white, and glass ends nearly solid. rshell draws the wallpaper
//! itself, though, so where it can prove that only the wallpaper is behind a
//! surface it checks against the wallpaper's own colours there.
//!
//! [`Backdrops`] holds what the compositor last reported and what was
//! measured, and [`Backdrops::backdrop`] is the one place every surface's
//! backdrop comes from.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use log::debug;

use crate::services::hyprland::{Blur, OutputSurfaces, SurfaceLayout};
use crate::services::output_router::Area;
use crate::services::wallpaper::{ImageRegion, WallpaperFit};
use crate::services::wallpaper_runtime::DecodedWallpaper;
use crate::theme::panel::{RefractionBackdrop, refraction_enabled};
use crate::theme::{Backdrop, BackdropPolicy, Color, Tokens};

/// The layer-shell namespace of the wallpaper surfaces.
pub(in crate::ui) const WALLPAPER_NAMESPACE: &str = "rshell.wallpaper";

/// rshell's layer surfaces that draw nothing: the wallpaper itself, the
/// click target and the blur region behind a popup, and the dock's hot edge.
/// None of them changes what is behind another surface.
const UNDRAWN: [&str; 4] = [
    WALLPAPER_NAMESPACE,
    "rshell-popup-backdrop",
    "rshell-popup-blur",
    "rshell-dock-edge",
];

/// The backdrop of every shell surface the compositor has mapped.
#[derive(Default)]
pub(in crate::ui) struct Backdrops {
    /// Where the compositor last said the windows and layer surfaces are.
    layout: Option<SurfaceLayout>,
    wallpaper: Measurements,

    /// The backdrop each mapped surface is moving to, by namespace and
    /// output name.
    fades: HashMap<(String, String), Fade>,

    /// How far the card of a surface sits inside it, by namespace, as top,
    /// right, bottom, and left px: the room a frost surface keeps for its
    /// shadow. A surface without an entry is all card.
    card_insets: HashMap<String, [i32; 4]>,

    /// Whether the wallpaper behind the card of some mapped surface asks for
    /// other tints than the assumed backdrop does.
    wallpaper_matters: bool,

    /// Whether the compositor handles glass and refraction through the
    /// Meniscus material manager instead of rshell's Wayland fallback.
    material_manager: bool,
}

/// The wallpaper's colours, measured region by region.
#[derive(Default)]
struct Measurements {
    shown: Option<(DecodedWallpaper, WallpaperFit)>,

    /// Counts the wallpapers shown, so that a region measured in an earlier
    /// one is dropped.
    generation: u64,

    /// The regions asked for, and the colours of those that are measured.
    regions: HashMap<ImageRegion, Option<Measured>>,

    /// The regions asked for since the shell last took them to measure.
    queued: Vec<Measuring>,
}

/// One measured region: its colours, or that it is not all wallpaper.
type Measured = Option<Backdrop>;

/// A region to measure: the wallpaper's generation, the wallpaper, and the
/// region of it.
pub(in crate::ui) type Measuring = (u64, DecodedWallpaper, ImageRegion);

/// A measured region of the wallpaper of that generation.
pub(super) type MeasuredRegion = (u64, ImageRegion, Measured);

/// A surface's backdrop on its way from one range to another.
#[derive(Clone, Copy)]
struct Fade {
    from: Backdrop,
    to: Backdrop,
    started: Instant,
}

// region:    --- Backdrops

impl Backdrops {
    /// Whether the compositor handles glass and refraction for this shell.
    pub(super) fn set_material_manager(&mut self, material_manager: bool) {
        self.material_manager = material_manager;
    }

    /// The regions that need measuring. The shell measures each off the
    /// GPUI thread and hands the result to [`Backdrops::set_measured`].
    pub(super) fn take_queued(&mut self) -> Vec<Measuring> {
        std::mem::take(&mut self.wallpaper.queued)
    }

    /// Take the compositor's new layout. Returns whether a surface's
    /// backdrop changed.
    pub(super) fn set_layout(&mut self, layout: Option<SurfaceLayout>, tokens: &Tokens) -> bool {
        let refraction_changed = self.layout != layout
            && (self.has_refraction_surfaces(self.layout.as_ref(), tokens)
                || self.has_refraction_surfaces(layout.as_ref(), tokens));
        self.layout = layout;
        self.refresh(tokens) || refraction_changed
    }

    /// Take the wallpaper now shown and its fit. Returns whether a surface's
    /// backdrop changed.
    pub(super) fn set_wallpaper(
        &mut self,
        wallpaper: Option<&DecodedWallpaper>,
        fit: WallpaperFit,
        tokens: &Tokens,
    ) -> bool {
        let same_fit = self
            .wallpaper
            .shown
            .as_ref()
            .is_some_and(|(_, shown)| *shown == fit);
        let same = match (&self.wallpaper.shown, wallpaper) {
            (Some((shown, _)), Some(wallpaper)) => {
                std::sync::Arc::ptr_eq(&shown.render_image, &wallpaper.render_image)
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.wallpaper.generation += 1;
            self.wallpaper.regions.clear();
            self.wallpaper.queued.clear();
        }
        self.wallpaper.shown = wallpaper.map(|wallpaper| (wallpaper.clone(), fit));
        self.refresh(tokens) || !same || (wallpaper.is_some() && !same_fit)
    }

    /// Take how far the card of the surfaces `namespace` sits inside them.
    /// Their text is on the card, so their backdrop is what lies behind the
    /// card. It applies from the compositor's next layout, which is the
    /// first to hold a surface that is about to open.
    pub(in crate::ui) fn set_card_inset(&mut self, namespace: &str, inset: [i32; 4]) {
        self.card_insets.insert(namespace.to_owned(), inset);
    }

    /// Take one measured region. Returns whether a surface's backdrop changed.
    pub(super) fn set_measured(&mut self, result: MeasuredRegion, tokens: &Tokens) -> bool {
        let (generation, region, backdrop) = result;
        if generation != self.wallpaper.generation {
            return false;
        }
        self.wallpaper.regions.insert(region, Some(backdrop));
        self.refresh(tokens)
    }

    /// The backdrop to check the surface `namespace` against now, and
    /// whether it is still moving. `output` names the surface's output, or
    /// is `None` for a surface that does not know it; then every output's
    /// surface of that namespace counts.
    ///
    /// `None` when the compositor has not mapped the surface, or has not
    /// said so yet. Its backdrop is then the assumed one.
    pub(in crate::ui) fn backdrop(
        &self,
        namespace: &str,
        output: Option<&str>,
        tokens: &Tokens,
    ) -> Option<(Backdrop, bool)> {
        let now = Instant::now();
        self.fades
            .iter()
            .filter(|((name, on), _)| name == namespace && output.is_none_or(|output| on == output))
            .map(|(_, fade)| fade.shown(now, tokens))
            .reduce(|(range, moving), (other, also)| (range.union(other), moving || also))
    }

    /// Whether a moving window could affect a surface's tint or refraction.
    /// The compositor sends no movement event, so the shell polls its layout.
    pub(super) fn window_can_change_backdrop(&self, tokens: &Tokens) -> bool {
        self.wallpaper_matters || self.has_refraction_surfaces(self.layout.as_ref(), tokens)
    }

    fn has_refraction_surfaces(&self, layout: Option<&SurfaceLayout>, tokens: &Tokens) -> bool {
        !self.material_manager
            && self
                .wallpaper
                .shown
                .as_ref()
                .is_some_and(|(wallpaper, _)| !wallpaper.uniform)
            && refraction_enabled(tokens)
            && layout
                .into_iter()
                .flat_map(|layout| &layout.outputs)
                .any(|output| {
                    output.layers.iter().any(|(name, _)| {
                        self.card_insets.contains_key(name)
                            || name == super::BAR_NAMESPACE
                            || name == crate::ui::dock::NAMESPACE
                    })
                })
    }

    /// The shown wallpaper under a uniquely identified surface. Use the
    /// real surface position and mask any intervening window or layer.
    pub(super) fn refraction(
        &self,
        namespace: &str,
        tokens: &Tokens,
    ) -> Option<RefractionBackdrop> {
        if self.material_manager || !refraction_enabled(tokens) {
            return None;
        }
        let (wallpaper, fit) = self.wallpaper.shown.as_ref()?;
        if wallpaper.uniform {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let mut layers = layout.outputs.iter().flat_map(|output| {
            output
                .layers
                .iter()
                .enumerate()
                .filter_map(move |(depth, (name, area))| {
                    (name == namespace).then_some((output, depth, *area))
                })
        });
        let (output, depth, surface) = layers.next()?;
        let [top, right, bottom, left] =
            self.card_insets.get(namespace).copied().unwrap_or_default();
        let nub = if self.card_insets.contains_key(namespace) {
            tokens.meniscus().frost.nub.height
        } else {
            0.
        };
        let reach = tokens.controls.lighting.refraction_shift + nub;
        let sample = Area::new(
            surface.x + left,
            surface.y + top,
            surface.width - left - right,
            surface.height - top - bottom,
        )
        .grown(reach.ceil() as i32)
        .clipped(output.size)?;
        if layers.next().is_some() || !wallpaper_covers(output) {
            return None;
        }
        let occlusions: Vec<Area> = output
            .windows
            .iter()
            .chain(
                output.layers[..depth]
                    .iter()
                    .filter(|(name, _)| !UNDRAWN.contains(&name.as_str()))
                    .map(|(_, bounds)| bounds),
            )
            .filter(|bounds| bounds.intersects(&sample))
            .copied()
            .collect();
        if occlusions.iter().any(|bounds| {
            bounds.x <= sample.x
                && bounds.y <= sample.y
                && bounds.x + bounds.width >= sample.x + sample.width
                && bounds.y + bounds.height >= sample.y + sample.height
        }) {
            return None;
        }
        Some(RefractionBackdrop {
            wallpaper: wallpaper.render_image.clone(),
            wallpaper_size: [wallpaper.width, wallpaper.height],
            fit: *fit,
            output: output.size,
            surface,
            sample,
            occlusions,
        })
    }

    /// Work out every mapped surface's backdrop again and start a fade for
    /// each one that changed. Returns whether any did.
    fn refresh(&mut self, tokens: &Tokens) -> bool {
        let assumed = tokens.meniscus().contrast.backdrop();
        let measure = tokens.meniscus().contrast.measure_wallpaper;
        let assumed_tints = tints(&tokens.over(assumed));
        self.wallpaper_matters = false;
        let mut targets = Vec::new();
        for output in self.layout.iter().flat_map(|layout| &layout.outputs) {
            let mut namespaces: Vec<&str> = output
                .layers
                .iter()
                .map(|(namespace, _)| namespace.as_str())
                .filter(|namespace| {
                    namespace.starts_with("rshell-") && !UNDRAWN.contains(namespace)
                })
                .collect();
            namespaces.sort_unstable();
            namespaces.dedup();
            for namespace in namespaces {
                let blur = self
                    .layout
                    .as_ref()
                    .map_or(Blur::Unknown, |layout| layout.blur);
                let inset = self.card_insets.get(namespace).copied().unwrap_or_default();
                let measured = measure
                    .then(|| wallpaper_behind(output, namespace, inset, blur, &mut self.wallpaper))
                    .flatten();
                self.wallpaper_matters |=
                    measured.is_some_and(|(range, _)| tints(&tokens.over(range)) != assumed_tints);
                let blur_tone = match blur {
                    Blur::Kawase { tone, .. } => Some(tone),
                    Blur::Off | Blur::Unknown => None,
                };
                let policy = BackdropPolicy::from_meniscus(tokens.meniscus()).with_blur(blur_tone);
                let to = policy.choose(
                    measured.map(|(range, _)| range),
                    measured.is_some_and(|(_, alone)| alone),
                );
                targets.push(((namespace.to_owned(), output.name.clone()), to));
            }
        }

        let now = Instant::now();
        let mut changed = false;
        self.fades.retain(|key, _| {
            let mapped = targets.iter().any(|(target, _)| target == key);
            changed |= !mapped;
            mapped
        });
        for (key, to) in targets {
            // A surface is drawn over the assumed backdrop until the
            // compositor reports it, so that is where its first fade starts.
            let from = match self.fades.get(&key) {
                Some(fade) if fade.to == to => continue,
                Some(fade) if fade.shown(now, tokens).0 == to => continue,
                Some(fade) => fade.shown(now, tokens).0,
                None => assumed,
            };
            if from != to {
                changed = true;
            }
            let (namespace, output) = &key;
            let opacity = tokens.over(to).opacity;
            debug!(
                "{namespace} on {output}: checked against {} to {} ({}), glass {}, frost {}",
                to.darkest,
                to.lightest,
                if to == assumed {
                    "assumed"
                } else {
                    "wallpaper"
                },
                opacity.glass,
                opacity.frost,
            );
            self.fades.insert(
                key,
                Fade {
                    from,
                    to,
                    started: now,
                },
            );
        }
        changed
    }
}

/// The wallpaper's colours behind the cards of the surfaces of `namespace`
/// on `output`, and whether rshell can prove that nothing else is behind
/// them. A card is its surface without `inset` px at its top, right, bottom,
/// and left.
///
/// `None` unless rshell's wallpaper surface covers the output, the blur is
/// one whose colours rshell can bound, and the wallpaper there is measured.
///
/// Nothing else is behind the cards while no window on a visible workspace
/// and no drawn layer surface below them touches them, or the strip around
/// them that the compositor's blur mixes in. Another program's wallpaper is
/// such a layer surface. With xray the blur mixes in only the wallpaper, so
/// only what lies under the card itself counts.
fn wallpaper_behind(
    output: &OutputSurfaces,
    namespace: &str,
    inset: [i32; 4],
    blur: Blur,
    wallpaper: &mut Measurements,
) -> Option<(Backdrop, bool)> {
    let (reach, xray) = match blur {
        Blur::Off => (0, false),
        Blur::Kawase { reach, xray, .. } => (reach, xray),
        Blur::Unknown => return None,
    };
    if !wallpaper_covers(output) {
        return None;
    }
    let mut range: Option<Backdrop> = None;
    let mut alone = true;
    let [top, right, bottom, left] = inset;
    for (depth, (_, surface)) in output.layers.iter().enumerate() {
        if output.layers[depth].0 != namespace {
            continue;
        }
        let area = Area::new(
            surface.x + left,
            surface.y + top,
            surface.width - left - right,
            surface.height - top - bottom,
        );
        let mixed = area.grown(reach);
        let behind = if xray { area } else { mixed };
        let window = output
            .windows
            .iter()
            .any(|window| window.intersects(&behind));
        let layer = output.layers[..depth].iter().any(|(name, below)| {
            name != namespace && !UNDRAWN.contains(&name.as_str()) && below.intersects(&behind)
        });
        alone &= !window && !layer;
        let measured = wallpaper.backdrop(output.size, mixed)?;
        range = Some(range.map_or(measured, |range| range.union(measured)));
    }
    let range = range?;
    Some((range, alone))
}

fn wallpaper_covers(output: &OutputSurfaces) -> bool {
    // A fractional scale can leave the reported surface one px short.
    let [width, height] = output.size;
    output.layers.iter().any(|(name, at)| {
        name == WALLPAPER_NAMESPACE
            && at.x <= 0
            && at.y <= 0
            && at.x + at.width >= width - 1
            && at.y + at.height >= height - 1
    })
}

/// The tints the translucent materials are drawn with.
fn tints(tokens: &Tokens) -> [Color; 4] {
    [
        tokens.ambient.background,
        tokens.utility.background,
        tokens.frost.background,
        tokens.see_through,
    ]
}

// endregion: --- Backdrops

// region:    --- Measurements

impl Measurements {
    /// The wallpaper's colours in `area` of an output of `size` px. `None`
    /// when the wallpaper does not cover the area, or while the area is
    /// being measured; the first request for an area queues it.
    fn backdrop(&mut self, size: [i32; 2], area: Area) -> Option<Backdrop> {
        let (wallpaper, fit) = self.shown.as_ref()?;
        let region = fit.image_region(size, [wallpaper.width, wallpaper.height], area)?;
        if let Some(measured) = self.regions.get(&region) {
            return (*measured)?;
        }
        self.queued
            .push((self.generation, wallpaper.clone(), region));
        self.regions.insert(region, None);
        None
    }
}

// endregion: --- Measurements

// region:    --- Fade

impl Fade {
    /// The backdrop shown at `now`, and whether the fade is still running.
    ///
    /// The fade takes the medium duration on the in-out curve. Under reduced
    /// motion it is the 120 ms crossfade that replaces every motion.
    fn shown(&self, now: Instant, tokens: &Tokens) -> (Backdrop, bool) {
        let motion = tokens.motion;
        let reduced = tokens.preferences().reduced_motion;
        let duration = if reduced {
            motion.reduced
        } else {
            motion.durations.medium
        };
        let elapsed = now.saturating_duration_since(self.started);
        if self.from == self.to || duration == Duration::ZERO || elapsed >= duration {
            return (self.to, false);
        }
        let progress = elapsed.as_secs_f32() / duration.as_secs_f32();
        let eased = if reduced {
            progress
        } else {
            motion.ease_in_out.ease(progress)
        };
        (self.from.mix(self.to, eased), true)
    }
}

// endregion: --- Fade

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use crate::theme::{Color, Meniscus, Preferences};

    #[test]
    fn test_ui_shell_backdrop_refraction_window_obscures_then_reveals_the_wallpaper() -> Result<()>
    {
        // -- Setup & Fixtures
        let mut tokens = Tokens::default();
        tokens.set_compositor_blur(crate::theme::BlurCapability::Supported);
        let wallpaper = DecodedWallpaper {
            render_image: std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::from_fn(64, 64, |x, y| image::Rgba([x as u8, y as u8, 0, 255])),
            )])),
            width: 64,
            height: 64,
            accent: None,
            uniform: false,
        };
        let namespace = super::super::BAR_NAMESPACE;
        let surface = Area::new(0, 0, 64, 16);
        let layout = |windows| SurfaceLayout {
            blur: Blur::Off,
            outputs: vec![OutputSurfaces {
                name: "test-output".into(),
                size: [64, 64],
                windows,
                layers: vec![
                    (WALLPAPER_NAMESPACE.into(), Area::new(0, 0, 64, 64)),
                    (namespace.into(), surface),
                ],
            }],
        };
        let mut backdrops = Backdrops::default();
        backdrops.set_wallpaper(Some(&wallpaper), WallpaperFit::Fill, &tokens);

        // -- Exec & Check
        backdrops.set_layout(Some(layout(vec![])), &tokens);
        let visible = backdrops
            .refraction(namespace, &tokens)
            .ok_or("Should see wallpaper")?;
        assert_eq!(visible.surface, surface);
        assert!(backdrops.window_can_change_backdrop(&tokens));

        let window = Area::new(30, 10, 20, 30);
        backdrops.set_layout(Some(layout(vec![window])), &tokens);
        let masked = backdrops
            .refraction(namespace, &tokens)
            .ok_or("Should keep the unobstructed wallpaper")?;
        assert_eq!(masked.occlusions, [window]);
        backdrops.set_layout(Some(layout(vec![visible.sample])), &tokens);
        assert!(backdrops.refraction(namespace, &tokens).is_none());
        assert!(backdrops.window_can_change_backdrop(&tokens));

        backdrops.set_layout(Some(layout(vec![])), &tokens);
        assert!(backdrops.refraction(namespace, &tokens).is_some());
        backdrops.set_layout(None, &tokens);
        assert!(backdrops.refraction(namespace, &tokens).is_none());
        assert!(!backdrops.window_can_change_backdrop(&tokens));

        Ok(())
    }

    #[test]
    fn test_ui_shell_backdrop_refresh_one_px_jitter_with_unchanged_target_starts_no_new_fade()
    -> Result<()> {
        let tokens = Tokens::default();
        let namespace = super::super::BAR_NAMESPACE;
        let layout = |x: i32| SurfaceLayout {
            blur: Blur::Off,
            outputs: vec![OutputSurfaces {
                name: "test-output".into(),
                size: [64, 64],
                windows: vec![],
                layers: vec![(namespace.to_owned(), Area::new(x, 0, 64, 16))],
            }],
        };
        let mut backdrops = Backdrops::default();

        backdrops.layout = Some(layout(0));
        let _ = backdrops.refresh(&tokens);
        assert_eq!(backdrops.fades.len(), 1);
        let started = backdrops
            .fades
            .values()
            .next()
            .ok_or("missing fade")?
            .started;

        backdrops.layout = Some(layout(1));
        assert!(!backdrops.refresh(&tokens));
        assert_eq!(backdrops.fades.len(), 1);
        assert_eq!(
            backdrops
                .fades
                .values()
                .next()
                .ok_or("missing fade")?
                .started,
            started
        );
        Ok(())
    }

    #[test]
    fn test_ui_shell_backdrop_refresh_empty_target_removes_fades_without_reinsertion() -> Result<()>
    {
        let tokens = Tokens::default();
        let namespace = super::super::BAR_NAMESPACE;
        let layout = SurfaceLayout {
            blur: Blur::Off,
            outputs: vec![OutputSurfaces {
                name: "test-output".into(),
                size: [64, 64],
                windows: vec![],
                layers: vec![(namespace.to_owned(), Area::new(0, 0, 64, 16))],
            }],
        };
        let mut backdrops = Backdrops::default();

        backdrops.layout = Some(layout);
        // The target is the assumed backdrop, so nothing changes, but the
        // surface still gets its (settled) fade entry.
        assert!(!backdrops.refresh(&tokens));
        assert_eq!(backdrops.fades.len(), 1);

        // An empty target removes the fade once and reports the change.
        backdrops.layout = None;
        assert!(backdrops.refresh(&tokens));
        assert!(backdrops.fades.is_empty());

        // A repeated empty refresh is a no-op: no re-insertion, no change.
        assert!(!backdrops.refresh(&tokens));
        assert!(backdrops.fades.is_empty());
        Ok(())
    }

    #[test]
    fn test_ui_shell_backdrop_fade_shown_moves_between_the_backdrops_for_the_medium_duration()
    -> Result<()> {
        // -- Setup & Fixtures
        let mut tokens = Tokens::default();
        tokens.set_compositor_blur(crate::theme::BlurCapability::Supported);
        let now = Instant::now();
        let fade = |ago: u64| Fade {
            from: Backdrop::solid(Color::white()),
            to: Backdrop::default(),
            started: now - Duration::from_millis(ago),
        };

        // -- Exec
        let (start, starting) = fade(0).shown(now, &tokens);
        let (middle, moving) = fade(130).shown(now, &tokens);
        let (end, ending) = fade(260).shown(now, &tokens);

        // -- Check
        assert_eq!((start, starting), (Backdrop::solid(Color::white()), true));
        // Half of 260 ms on the in-out curve is half the way.
        assert!(moving);
        assert_eq!(middle.lightest, Color::white());
        assert!(
            (126..=129).contains(&middle.darkest.red),
            "{}",
            middle.darkest
        );
        assert_eq!((end, ending), (Backdrop::default(), false));

        Ok(())
    }

    #[test]
    fn test_ui_shell_backdrop_fade_shown_stays_settled_after_duration() -> Result<()> {
        // surface_tokens requests another frame only while shown reports moving;
        // past the duration it must stay settled so an idle bar does not redraw forever.
        let tokens = Tokens::default();
        let now = Instant::now();
        let fade = Fade {
            from: Backdrop::solid(Color::white()),
            to: Backdrop::default(),
            started: now - Duration::from_secs(10),
        };
        for _ in 0..3 {
            let (shown, moving) = fade.shown(now, &tokens);
            assert_eq!(shown, Backdrop::default());
            assert!(!moving);
        }
        Ok(())
    }

    #[test]
    fn test_ui_shell_backdrop_fade_shown_reduced_motion_is_the_short_crossfade() -> Result<()> {
        // -- Setup & Fixtures
        let tokens = Tokens::new(
            Meniscus::default(),
            Preferences {
                reduced_motion: true,
                ..Preferences::default()
            },
        );
        let now = Instant::now();
        let fade = |ago: u64| Fade {
            from: Backdrop::solid(Color::white()),
            to: Backdrop::default(),
            started: now - Duration::from_millis(ago),
        };

        // -- Exec
        let (quarter, moving) = fade(30).shown(now, &tokens);
        let (end, ending) = fade(120).shown(now, &tokens);

        // -- Check
        // 30 of 120 ms, with no curve: a quarter of the way to black.
        assert!(moving);
        assert_eq!(quarter.darkest, Color::from_rgb(191, 191, 191));
        assert_eq!((end, ending), (Backdrop::default(), false));

        Ok(())
    }
}

// endregion: --- Tests
