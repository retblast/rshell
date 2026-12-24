//! The on-screen display: a single-line frost pill under the bar.
//!
//! [`Osd`] is the one place that holds the notice and its expiry.
//! [`Osd::show`] publishes a message and [`Osd::fail`] a failure, and nothing
//! else writes the notice. Meniscus owns the notice value, the pill layout and
//! the slide or crossfade; rshell keeps the failure sentence from [`Mishap`]
//! and the layer surface the pill is drawn on.
//!
//! A failure reaches the pill as a plain sentence (HIG 7.4), and its raw error
//! goes to Diagnostics and the log. The bar never draws the notice (HIG 7.1):
//! the pill is a layer surface of its own, centred under the bar on the bar's
//! output. It takes no keyboard focus and no pointer input.
//!
//! The pill carries frost's shadow and rims (2.3), so its surface is larger
//! than the pill by the room the shadow needs, and the compositor blurs only
//! behind the pill.

use std::time::Instant;

use gpui::{
    AnyWindowHandle, Bounds, Context, Entity, IntoElement, Pixels, Render, Size, Subscription,
    Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, layer_shell, prelude::*, px,
};
use log::warn;
use meniscus_ui::osd::{
    OsdLayout, OsdNotice, OsdPresenter, PillFrame, PillMotion, PillRenderer, Presence,
};
use uuid::Uuid;

#[cfg(test)]
pub(in crate::ui) use meniscus_ui::osd::OsdNotice as Notice;

use super::mishap::Mishap;
use crate::services::diagnostics::FailureHistory;
use crate::services::popup_blur::{CardBlur, Mask as BlurMask, Placement as BlurPlacement};
use crate::theme::materials;
use crate::ui::bar;
use crate::ui::shell::{DeferredWindowRequest, ShellApp, defer_window_open};

/// Namespace of the pill's layer-shell surface.
pub(in crate::ui) const NAMESPACE: &str = "rshell-osd";

/// The OSD notice, its expiry, and the surface that shows it.
#[derive(Default)]
pub(in crate::ui) struct Osd {
    presenter: OsdPresenter,

    /// The failed action the current notice describes, when it is a failure.
    failure: Option<Mishap>,
    window: Option<AnyWindowHandle>,
    request: Option<DeferredWindowRequest>,
}

// region:    --- Osd

impl Osd {
    /// Show a message in the pill.
    pub(in crate::ui) fn show(&mut self, message: impl Into<String>) {
        self.failure = None;
        self.presenter.show(message);
    }

    pub(in crate::ui) fn show_level(&mut self, label: &'static str, percent: u8) {
        self.failure = None;
        self.presenter.show_level(label, percent);
    }

    /// Show a failure in the pill, as its sentence in the danger tone. The
    /// raw `detail` goes to `history`, which Diagnostics lists, and to the
    /// log. It never reaches the pill.
    pub(in crate::ui) fn fail(
        &mut self,
        mishap: Mishap,
        detail: impl Into<crate::Failure>,
        history: &mut FailureHistory,
    ) {
        let detail = detail.into();
        let action = mishap.action();
        warn!("{action} failed: {detail}");
        history.record(action, detail);
        self.failure = Some(mishap.clone());
        self.presenter
            .publish(OsdNotice::failure(mishap.sentence()));
    }

    /// The notice on screen, until it expires.
    pub(in crate::ui) fn notice(&self) -> Option<&OsdNotice> {
        self.presenter.notice()
    }

    /// The failed action the notice describes, while it is shown.
    pub(in crate::ui) fn failure(&self) -> Option<&Mishap> {
        self.failure.as_ref()
    }

    /// When the current notice expires.
    #[cfg(test)]
    pub(in crate::ui) fn deadline(&self) -> Option<Instant> {
        self.presenter.deadline()
    }

    /// Drop the notice once its deadline has passed.
    fn expire(&mut self, now: Instant) {
        self.presenter.expire(now);
        if self.presenter.notice().is_none() {
            self.failure = None;
        }
    }

    fn clear(&mut self) {
        self.presenter.clear();
        self.failure = None;
    }

    /// Whether the notice changed since the last call.
    fn take_change(&mut self) -> bool {
        self.presenter.take_change()
    }
}

// endregion: --- Osd

// region:    --- ShellApp

impl ShellApp {
    /// Expire the notice, and open the pill when a notice has no surface.
    pub(in crate::ui) fn sync_osd(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.osd.expire(now);
        if self.osd.take_change() {
            cx.notify();
        }
        if self.osd.notice().is_some() && self.osd.window.is_none() && self.osd.request.is_none() {
            self.open_osd(cx);
        }
    }

    fn open_osd(&mut self, cx: &mut Context<Self>) {
        let Some(notice) = self.osd.notice().cloned() else {
            return;
        };
        let request = DeferredWindowRequest::default();
        self.osd.request = Some(request.clone());
        let layout = OsdLayout::new(&notice, &self.tokens, self.bar_width(), cx);
        // The pill's tint is checked against what is behind the pill, not
        // against what is behind the room for its shadow.
        self.backdrops.set_card_inset(
            NAMESPACE,
            [
                layout.pill.top(),
                layout.surface.width - layout.pill.right(),
                layout.surface.height - layout.pill.bottom(),
                layout.pill.left(),
            ]
            .map(|side| f32::from(side).round() as i32),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                gpui::point(px(0.), px(0.)),
                layout.surface,
            ))),
            display_id: self.bar_target.as_ref().map(|target| target.display_id),
            titlebar: None,
            focus: false,
            window_background: WindowBackgroundAppearance::Transparent,
            kind: gpui::WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: NAMESPACE.to_owned(),
                layer: layer_shell::Layer::Overlay,
                anchor: layer_shell::Anchor::TOP,
                exclusive_zone: Some(px(-1.)),
                // The surface starts at the bar's bottom edge, so that edge
                // clips the pill as it slides out.
                margin: Some((px(bar::BAR_HEIGHT), px(0.), px(0.), px(0.))),
                keyboard_interactivity: layer_shell::KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let shell = cx.entity();
        defer_window_open(
            cx,
            request,
            "OSD pill",
            options,
            move |window, cx| {
                // The pill is never a pointer target, so a click reaches the
                // application below it.
                window.set_input_region(Some(&[]));
                cx.new(|cx| Pill {
                    _observe: cx.observe(&shell, |_, _, cx| cx.notify()),
                    shell,
                    notice,
                    presence: Presence::entering(Instant::now()),
                    sized: None,
                    left: false,
                    renderer: PillRenderer::new(),
                    blur: CardBlur::default(),
                })
            },
            |shell, handle| {
                shell.osd.request = None;
                shell.osd.window = Some(handle);
            },
            |shell| {
                shell.osd.request = None;
                shell.osd.clear();
            },
        );
    }

    /// Close the pill's surface. A notice that is still current opens a new
    /// one on the next sync.
    pub(in crate::ui) fn close_osd(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.osd.request.take() {
            request.cancel();
        }
        if let Some(window) = self.osd.window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Close the surface `pill` once it has slid away, unless a new notice
    /// arrived in the meantime.
    fn finish_osd(&mut self, pill: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.osd.notice().is_none() && self.osd.window == Some(pill) {
            self.close_osd(cx);
        }
    }

    /// The logical width of the bar's output, when the compositor reported it.
    fn bar_width(&self) -> Option<f32> {
        self.bar_target.as_ref().map(|target| target.logical_width)
    }
}

// endregion: --- ShellApp

// region:    --- Pill

/// The pill's root view.
struct Pill {
    shell: Entity<ShellApp>,

    /// The notice drawn. It stays while the pill leaves.
    notice: OsdNotice,
    presence: Presence,

    /// The viewport and surface size of the last resize request, so a
    /// compositor that keeps another size is asked once.
    sized: Option<(Size<Pixels>, Size<Pixels>)>,

    /// Whether the pill has asked the shell to close its surface.
    left: bool,

    /// Meniscus's depth, rims and refraction for the pill.
    renderer: PillRenderer,

    /// The compositor's blur behind the pill.
    blur: CardBlur,
    _observe: Subscription,
}

impl Render for Pill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tokens, bar_width, current, material_manager) = {
            let shell = self.shell.read(cx);
            (
                shell.surface_tokens(NAMESPACE, None, window),
                shell.bar_width(),
                shell.osd.notice().cloned(),
                shell.uses_material_manager(),
            )
        };
        let osd = tokens.meniscus().osd;
        let motion = PillMotion::new(&tokens);
        let now = Instant::now();

        match current {
            Some(notice) => {
                self.notice = notice;
                self.left = false;
                self.presence.turn(1., now, motion.duration);
            }
            None => self.presence.turn(0., now, motion.duration),
        }
        let presence = self.presence.at(now, motion.duration);
        if presence != self.presence.target() {
            window.request_animation_frame();
        } else if self.presence.leaving() && !self.left {
            self.left = true;
            let shell = self.shell.clone();
            let pill = window.window_handle();
            // GPUI updates the window once more after it has drawn this
            // frame, so a task closes the surface once that frame is over.
            cx.spawn(async move |_, cx| shell.update(cx, |shell, cx| shell.finish_osd(pill, cx)))
                .detach();
        }

        let viewport = window.viewport_size();
        let layout = OsdLayout::new(&self.notice, &tokens, bar_width, cx);
        let OsdLayout { surface, .. } = layout;
        if self.sized != Some((viewport, surface)) {
            self.sized = Some((viewport, surface));
            if surface != viewport {
                window.resize(surface);
            }
        }

        // The compositor blurs only behind the pill, and only while the pill
        // is in place, because the blur does not follow the slide.
        let in_place = presence == 1. && viewport == surface;
        if material_manager {
            self.blur.sync(None, None, BlurMask::Empty);
            self.shell
                .read(cx)
                .configure_surface(window, &tokens, false);
        } else {
            let placement = bar_width
                .filter(|_| {
                    materials::glass_window_background(&tokens)
                        == WindowBackgroundAppearance::Blurred
                })
                .zip(window.display(cx).and_then(|display| display.uuid().ok()))
                .map(|(bar, output)| blur_placement(&layout, bar, output));
            self.blur.sync(
                self.shell.read(cx).display_socket.as_ref(),
                placement,
                if in_place {
                    blur_mask(&layout)
                } else {
                    BlurMask::Empty
                },
            );
        }

        let pose = motion.pose(presence, self.presence.leaving(), osd.gap + osd.height);
        let backdrop = if presence == 1. {
            self.shell.read(cx).refraction_backdrop(NAMESPACE, &tokens)
        } else {
            None
        };
        self.renderer.render(
            PillFrame {
                notice: &self.notice,
                layout: &layout,
                pose,
                backdrop,
            },
            &tokens,
            window,
            cx,
        )
    }
}

// endregion: --- Pill

// region:    --- Support

/// The part of the surface the compositor blurs: the inside of the pill.
fn blur_mask(layout: &OsdLayout) -> BlurMask {
    BlurMask::Outline(
        layout
            .blur_outline()
            .into_iter()
            .map(|[x, y]| gpui::point(px(x), px(y)))
            .collect(),
    )
}

/// Where the surface is on `output`, an output `bar_width` px wide: the
/// compositor centres it under the bar.
fn blur_placement(layout: &OsdLayout, bar_width: f32, output: Uuid) -> BlurPlacement {
    let width = f32::from(layout.surface.width);
    BlurPlacement {
        output,
        x: ((bar_width - width) / 2.).floor() as i32,
        y: bar::BAR_HEIGHT as i32,
        width: width as i32,
        height: f32::from(layout.surface.height) as i32,
    }
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
impl Osd {
    /// The pill's surface, when it is open.
    pub(in crate::ui) fn window(&self) -> Option<AnyWindowHandle> {
        self.window
    }
}

/// What the pill draws, for the scenario tests.
#[cfg(test)]
pub(in crate::ui) struct Drawn {
    pub text: String,
    pub failure: bool,

    /// The pill's offset from its resting place in px, halfway through its
    /// entrance.
    pub halfway_offset: f32,
    pub halfway_opacity: f32,
    pub duration: std::time::Duration,

    /// The pill on its surface, and that surface's size.
    pub pill: Bounds<Pixels>,
    pub surface: Size<Pixels>,

    /// The rectangles of the surface the compositor blurs, as
    /// `(x, y, width, height)`.
    pub blurred: Vec<(i32, i32, i32, i32)>,
}

/// Read what the pill in `window` draws.
#[cfg(test)]
pub(in crate::ui) fn drawn(
    window: AnyWindowHandle,
    cx: &mut gpui::TestAppContext,
) -> core::result::Result<Drawn, Box<dyn std::error::Error>> {
    let pill = window.downcast::<Pill>().ok_or("Should be the OSD pill")?;
    Ok(pill.update(cx, |pill, _, cx| {
        let shell = pill.shell.read(cx);
        let tokens = shell.tokens().clone();
        let osd = tokens.meniscus().osd;
        let motion = PillMotion::new(&tokens);
        let halfway = motion.pose(0.5, false, osd.gap + osd.height);
        let layout = OsdLayout::new(&pill.notice, &tokens, shell.bar_width(), cx);
        let blurred = match blur_mask(&layout) {
            BlurMask::Outline(outline) => crate::services::popup_blur::mask_rectangles(
                &outline,
                f32::from(layout.surface.width) as i32,
                f32::from(layout.surface.height) as i32,
            ),
            BlurMask::Empty => Vec::new(),
        };
        Drawn {
            text: pill.notice.text(),
            failure: pill.notice.tone == meniscus_ui::osd::OsdTone::Danger,
            halfway_offset: halfway.offset,
            halfway_opacity: halfway.opacity,
            duration: motion.duration,
            pill: layout.pill,
            surface: layout.surface,
            blurred,
        }
    })?)
}

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    #[expect(clippy::disallowed_methods, reason = "legacy: lane 4")]
    fn test_ui_osd_show_gives_each_notice_its_own_deadline() -> Result<()> {
        // -- Setup & Fixtures
        let mut osd = Osd::default();
        assert_eq!(osd.notice(), None);

        // -- Exec
        osd.show("first");
        let first = osd.deadline().ok_or("Should have a deadline")?;
        std::thread::sleep(std::time::Duration::from_millis(2));
        osd.show("second");
        let second = osd.deadline().ok_or("Should have a deadline")?;

        // -- Check
        assert_eq!(osd.notice().map(OsdNotice::text).as_deref(), Some("second"));
        assert!(second > first);
        // The first notice's deadline does not clear the second.
        osd.expire(first);
        assert_eq!(osd.notice().map(OsdNotice::text).as_deref(), Some("second"));
        osd.expire(second);
        assert_eq!(osd.notice(), None);
        assert_eq!(osd.deadline(), None);

        Ok(())
    }

    #[test]
    fn test_ui_osd_fail_shows_the_sentence_and_keeps_the_raw_error_for_diagnostics() -> Result<()> {
        // -- Setup & Fixtures
        let mut osd = Osd::default();
        let mut history = FailureHistory::default();

        // -- Exec
        osd.fail(
            Mishap::Volume,
            crate::Error::custom("wpctl: os error 2"),
            &mut history,
        );

        // -- Check
        let notice = osd.notice().ok_or("Should hold the failure")?;
        assert_eq!(notice.text(), "Couldn't change the volume");
        assert_eq!(notice.tone, meniscus_ui::osd::OsdTone::Danger);
        assert_eq!(osd.failure(), Some(&Mishap::Volume));
        // The raw error is kept for Diagnostics.
        let recorded = history.entries().next().ok_or("Should record the error")?;
        assert_eq!(recorded.action, "Read or adjust volume");
        assert_eq!(recorded.message.to_string(), "wpctl: os error 2");

        Ok(())
    }

    #[test]
    fn test_ui_osd_fail_expiry_clears_the_failed_action() -> Result<()> {
        // -- Setup & Fixtures
        let mut osd = Osd::default();
        let now = Instant::now();

        // -- Exec
        osd.presenter
            .publish_at(OsdNotice::failure(Mishap::Volume.sentence()), now);
        osd.failure = Some(Mishap::Volume);
        osd.expire(now + meniscus_ui::osd::OSD_DURATION);

        // -- Check
        assert_eq!(osd.notice(), None);
        assert_eq!(osd.failure(), None);

        Ok(())
    }
}

// endregion: --- Tests
