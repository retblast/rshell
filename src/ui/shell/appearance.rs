//! The tokens each surface draws with, raised for what is behind it.

use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, Context, Entity, Global, Pixels, Point, Subscription, Task, Window,
    point, px,
};
use uuid::Uuid;

use crate::services::hyprland::{self, SocketPaths};
use crate::theme::{Tokens, materials};
use crate::ui::shell::{BAR_NAMESPACE, ShellApp};

#[derive(Default)]
struct PassivePointerSource(Weak<PassivePointer>);

impl Global for PassivePointerSource {}

/// The short-lived OSD and toast share a single cursor sampler.
pub(in crate::ui) struct PassivePointer {
    position: Entity<Option<[f32; 2]>>,
    _sampling: Task<()>,
}

impl PassivePointer {
    pub(in crate::ui) fn watch<T: 'static>(
        shell: &Entity<ShellApp>,
        cx: &mut Context<T>,
    ) -> Option<(Rc<Self>, Subscription)> {
        let shell = shell.read(cx);
        let preferences = shell.tokens.preferences();
        if shell.material_manager
            || shell.offline_mode
            || preferences.reduced_motion
            || preferences.high_contrast
        {
            return None;
        }
        let existing = cx.default_global::<PassivePointerSource>().0.upgrade();
        let source = if let Some(source) = existing {
            source
        } else {
            let paths = SocketPaths::from_env()?;
            let position = cx.new(|_| None);
            let weak = position.downgrade();
            let sampling = cx.spawn(async move |_, cx| {
                loop {
                    let probe = paths.clone();
                    let next = cx
                        .background_executor()
                        .spawn(async move { hyprland::cursor_position(&probe).ok() })
                        .await;
                    if weak
                        .update(cx, |position, cx| {
                            if *position != next {
                                *position = next;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(32))
                        .await;
                }
            });
            let source = Rc::new(Self {
                position,
                _sampling: sampling,
            });
            cx.default_global::<PassivePointerSource>().0 = Rc::downgrade(&source);
            source
        };
        let redraw = cx.observe(&source.position, |_, _, cx| cx.notify());
        Some((source, redraw))
    }

    pub(in crate::ui) fn on_output(
        &self,
        shell: &ShellApp,
        window: &Window,
        cx: &App,
    ) -> Option<Point<Pixels>> {
        let [x, y] = (*self.position.read(cx))?;
        let display = window.display(cx)?;
        let uuid = display.uuid().ok();
        let route = shell.output_router.outputs().find(|route| {
            uuid == Some(Uuid::new_v5(&Uuid::NAMESPACE_DNS, route.name().as_bytes()))
        });
        let origin = route
            .and_then(|route| route.origin())
            .map_or(display.bounds().origin, |[x, y]| point(px(x), px(y)));
        let local = point(px(x), px(y)) - origin;
        Bounds::new(point(px(0.), px(0.)), shell.logical_display_size(&*display))
            .contains(&local)
            .then_some(local)
    }
}

/// Whether client-side shadows and highlights are drawn for a compositor
/// that uses the material manager.
pub(in crate::ui) fn client_fx_enabled(uses_material_manager: bool) -> bool {
    !uses_material_manager
}

impl ShellApp {
    /// Whether the compositor supports the Meniscus material manager protocol.
    pub(in crate::ui) fn uses_material_manager(&self) -> bool {
        self.material_manager
    }

    /// Whether this surface draws its own shadows and highlights.
    ///
    /// The material manager owns those effects, so client-side FX would
    /// duplicate them. Compositors without it keep the client-side fallback.
    pub(in crate::ui) fn draws_client_fx(&self) -> bool {
        client_fx_enabled(self.material_manager)
    }

    /// Configure a surface for the compositor path in use.
    pub(in crate::ui) fn configure_surface(
        &self,
        window: &mut Window,
        tokens: &Tokens,
        overlay_split: bool,
    ) {
        if self.material_manager {
            crate::theme::compositor::configure_window(window, tokens, overlay_split);
        } else {
            window.set_background_appearance(materials::glass_window_background(tokens));
        }
    }

    /// The tokens before any surface's backdrop is known.
    #[cfg(test)]
    pub fn tokens(&self) -> &Tokens {
        &self.tokens
    }

    /// The tokens the layer surface `namespace` draws with, and whether they
    /// are still changing.
    ///
    /// Every translucent surface takes its tokens here, so one rule decides
    /// what each is checked against. While only the wallpaper is behind the
    /// surface, its tints rise only as far as the wallpaper there needs.
    /// Otherwise, and until the compositor has reported the surface, they
    /// rise for the assumed worst case. `output` names the surface's output
    /// when the caller knows it.
    pub fn backdrop_tokens(&self, namespace: &str, output: Option<&str>) -> (Tokens, bool) {
        match self.backdrops.backdrop(namespace, output, &self.tokens) {
            Some((backdrop, moving)) => (self.tokens.over(backdrop), moving),
            None => {
                self.session.refresh_surfaces();
                (self.tokens.clone(), false)
            }
        }
    }

    /// [`ShellApp::backdrop_tokens`] for a surface that is being drawn in
    /// `window`: it asks for another frame while the tokens are changing.
    pub fn surface_tokens(
        &self,
        namespace: &str,
        output: Option<&str>,
        window: &mut Window,
    ) -> Tokens {
        let (tokens, moving) = self.backdrop_tokens(namespace, output);
        if moving {
            window.request_animation_frame();
        }
        if namespace == BAR_NAMESPACE {
            tokens.with_bar_lighting()
        } else {
            tokens
        }
    }

    /// The tokens the bar draws with on its output.
    pub fn bar_tokens(&self, window: &mut Window) -> Tokens {
        self.surface_tokens(BAR_NAMESPACE, self.bar_output(), window)
    }

    pub(in crate::ui) fn refraction_backdrop(
        &self,
        namespace: &str,
        tokens: &Tokens,
    ) -> Option<crate::theme::panel::RefractionBackdrop> {
        self.backdrops.refraction(namespace, tokens)
    }

    /// The tokens the bar is moving to, for reporting what it draws.
    pub fn bar_backdrop_tokens(&self) -> Tokens {
        self.backdrop_tokens(BAR_NAMESPACE, self.bar_output()).0
    }

    /// The name of the output that carries the bar, when it is known.
    fn bar_output(&self) -> Option<&str> {
        self.bar_target.as_ref()?.monitor_name.as_deref()
    }

    /// Finish a change to the backdrops: poll the compositor's layout only
    /// while a window that moves could change a tint, measure the wallpaper
    /// regions they asked for on the background executor, and draw every
    /// surface again if a backdrop `changed`.
    pub(super) fn backdrops_updated(&mut self, changed: bool, cx: &mut Context<Self>) {
        self.session
            .poll_surfaces(self.backdrops.window_can_change_backdrop(&self.tokens));
        for (generation, wallpaper, region) in self.backdrops.take_queued() {
            let measuring = cx
                .background_executor()
                .spawn(async move { (generation, region, wallpaper.backdrop(region)) });
            cx.spawn(async move |weak, cx| {
                let measured = measuring.await;
                let _ = weak.update(cx, |shell, cx| {
                    let changed = shell.backdrops.set_measured(measured, &shell.tokens);
                    shell.backdrops_updated(changed, cx);
                });
            })
            .detach();
        }
        if changed {
            cx.notify();
            cx.refresh_windows();
        }
    }

    /// Tell the backdrops which wallpaper is shown and how it is fitted.
    pub(super) fn sync_backdrop_wallpaper(&mut self, cx: &mut Context<Self>) {
        let fit = self.wallpaper_runtime.settings().fit;
        let changed =
            self.backdrops
                .set_wallpaper(self.background_image.as_ref(), fit, &self.tokens);
        self.backdrops_updated(changed, cx);
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::client_fx_enabled;

    #[test]
    fn test_ui_client_fx_enabled_only_without_material_manager() {
        // The material manager owns shadows and highlights, so the client
        // must not duplicate them. Without it, the fallback stays on.
        assert!(!client_fx_enabled(true));
        assert!(client_fx_enabled(false));
    }
}

// endregion: --- Tests
