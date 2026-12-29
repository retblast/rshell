//! The transient notification card, separate from notification history.

use std::sync::PoisonError;
use std::time::Instant;

use gpui::{
    AnyWindowHandle, Bounds, Context, Entity, IntoElement, Pixels, Render, Size, Subscription,
    Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, div, layer_shell, point,
    prelude::*, px,
};

use crate::domain::{Notification, NotificationId, WindowId};
use crate::services::popup_blur::{CardBlur, Mask as BlurMask, Placement as BlurPlacement};
use crate::theme::panel::RefractionPaint;
use crate::theme::{Card, Tokens, materials};
use crate::ui::bar;
use crate::ui::shell::{DeferredWindowRequest, ShellApp, defer_window_open};
use meniscus_ui::toast::{
    ToastAction, ToastData, ToastFrame, ToastLayout, ToastMotion, ToastPresence, ToastRenderer,
};

/// The layer-shell namespace of a notification toast.
const NAMESPACE: &str = "rshell-notification-toast";
const TOAST_TOP: f32 = bar::BAR_HEIGHT + 8.;
const TOAST_RIGHT: f32 = 12.;

/// The card slides across its right margin while it enters and leaves.
const TOAST_TRAVEL: f32 = TOAST_RIGHT;

/// The notification data from the domain model, in Meniscus's toast shape.
fn toast_data(notice: &Notification) -> ToastData {
    ToastData {
        app: notice.app_name().to_owned(),
        summary: notice.summary().to_owned(),
        body: notice.body().to_owned(),
        actions: notice
            .actions()
            .iter()
            .map(|action| ToastAction {
                key: action.key.clone(),
                label: action.label.clone(),
            })
            .collect(),
        ..Default::default()
    }
}

impl ShellApp {
    pub(in crate::ui) fn toggle_notification_dnd(&mut self, cx: &mut Context<Self>) {
        self.notification_dnd = !self.notification_dnd;
        if self.notification_dnd
            && self
                .notification_toast_notice
                .as_ref()
                .is_some_and(|notice| !notice.is_critical())
        {
            self.close_notification_toast(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn notification_announcement(&self) -> Option<String> {
        let notice = self.notification_toast_notice.as_ref()?;
        Some(format!("{}: {}", notice.app_name(), notice.summary()))
    }

    #[expect(clippy::disallowed_methods, reason = "legacy: lane 10")]
    pub(in crate::ui) fn sync_notification_toast(&mut self, revision: u64, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self.notification_toast.expire(now) {
            self.notification_toast_notice = None;
            self.close_notification_toast(cx);
        }
        if revision == self.last_notification_revision {
            return;
        }
        let (arrival, active, current_revision) = {
            let coordinator = self
                .notification_coordinator
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let state = coordinator.state();
            let arrival = state
                .latest_arrival_after(self.last_notification_revision, self.notification_dnd)
                .map(|tracked| (tracked.notification.clone(), tracked.version));
            let active = self
                .notification_toast_notice
                .as_ref()
                .is_none_or(|notice| {
                    state.tracked(notice.id()).is_some_and(|tracked| {
                        tracked.close_reason.is_none()
                            && (!self.notification_dnd || tracked.notification.is_critical())
                    })
                });
            (arrival, active, state.revision())
        };
        self.last_notification_revision = current_revision;
        if !active {
            self.close_notification_toast(cx);
        }
        if let Some((notice, version)) = arrival
            && self.availability.command_session().is_some()
        {
            let data = toast_data(&notice);
            self.notification_toast.present(data, version, now);
            self.notification_toast_notice = Some(notice);
            if self.toast_window.is_none() && self.toast_request.is_none() {
                self.open_notification_toast(cx);
            }
        }
        cx.notify();
    }

    fn open_notification_toast(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.notification_toast.current().cloned() else {
            return;
        };
        let layout = ToastLayout::new(&entry.data, &self.tokens);
        let card = layout.surface;
        let request = DeferredWindowRequest::default();
        self.toast_request = Some(request.clone());
        let shell = cx.entity();
        let display_id = self.bar_target.as_ref().map(|target| target.display_id);
        let display = cx
            .displays()
            .into_iter()
            .find(|display| Some(display.id()) == display_id)
            .or_else(|| cx.primary_display());
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                card,
            ))),
            display_id,
            titlebar: None,
            focus: false,
            window_background: WindowBackgroundAppearance::Transparent,
            kind: gpui::WindowKind::LayerShell(layer_shell::LayerShellOptions {
                namespace: NAMESPACE.to_owned(),
                layer: layer_shell::Layer::Overlay,
                anchor: layer_shell::Anchor::TOP | layer_shell::Anchor::RIGHT,
                exclusive_zone: Some(px(-1.)),
                margin: Some((px(TOAST_TOP), px(TOAST_RIGHT), px(0.), px(0.))),
                keyboard_interactivity: layer_shell::KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        // The card keeps its place under the bar's right end.
        if let Some(display) = display {
            let output = self.logical_display_size(&*display);
            options.display_id = Some(display.id());
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(
                point(output.width - px(TOAST_RIGHT) - card.width, px(TOAST_TOP)),
                card,
            )));
        }
        let notice = self.notification_toast_notice.clone();
        let data = entry.data;
        let version = entry.version;
        let revision = self.notification_toast.revision();
        defer_window_open(
            cx,
            request,
            "notification card",
            options,
            move |_, cx| {
                cx.new(|cx| {
                    let observe = cx.observe(&shell, |_, _, cx| cx.notify());
                    ToastView::new(shell, data, version, revision, notice, layout, observe)
                })
            },
            |shell, handle| {
                shell.toast_request = None;
                shell.toast_window = Some(handle);
            },
            |shell| {
                shell.toast_request = None;
                shell.notification_toast.clear();
                shell.notification_toast_notice = None;
            },
        );
    }

    fn activate_notification_toast(
        &mut self,
        id: &NotificationId,
        version: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(notice) = self
            .notification_toast_notice
            .as_ref()
            .filter(|notice| notice.id() == id)
            .cloned()
        else {
            return;
        };
        if self
            .notification_toast
            .current()
            .is_none_or(|entry| entry.version != version)
        {
            return;
        }
        if notice
            .actions()
            .iter()
            .any(|action| action.key == "default")
        {
            self.close_notification_toast(cx);
            self.invoke_notification_action(id.clone(), version, "default".to_owned(), cx);
            return;
        }
        let target = notification_target(&notice, &self.dock_apps, self.state().focused_window());
        self.close_notification_toast(cx);
        if let Some(target) = target {
            self.request_window(target);
        }
        cx.notify();
    }

    /// Close the toast card, letting it slide away before its surface closes.
    pub(in crate::ui) fn close_notification_toast(&mut self, cx: &mut Context<Self>) {
        self.notification_toast.clear();
        self.notification_toast_notice = None;
        if let Some(request) = self.toast_request.take() {
            request.cancel();
        }
        cx.notify();
    }

    /// Close the toast card and its surface at once, for teardown paths.
    pub(in crate::ui) fn discard_notification_toast(&mut self, cx: &mut Context<Self>) {
        self.notification_toast.clear();
        self.notification_toast_notice = None;
        if let Some(request) = self.toast_request.take() {
            request.cancel();
        }
        self.remove_notification_toast_window(cx);
    }

    /// Close the toast surface once its card has slid away.
    fn finish_notification_toast(&mut self, toast: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.notification_toast.current().is_none() && self.toast_window == Some(toast) {
            self.remove_notification_toast_window(cx);
        }
    }

    fn remove_notification_toast_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.toast_window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

fn notification_target(
    notice: &Notification,
    apps: &[crate::services::dock::DockApp],
    focused: Option<&WindowId>,
) -> Option<WindowId> {
    let identity = notice
        .desktop_entry()
        .unwrap_or_else(|| notice.app_name())
        .trim();
    let identity = identity.strip_suffix(".desktop").unwrap_or(identity);
    if identity.is_empty() {
        return None;
    }
    let mut matches = apps.iter().filter(|app| {
        app.is_running()
            && (app
                .key
                .trim_end_matches(".desktop")
                .eq_ignore_ascii_case(identity)
                || (notice.desktop_entry().is_none() && app.name.eq_ignore_ascii_case(identity)))
    });
    let app = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    app.preferred_window(focused)
        .map(|window| WindowId::new(window.address.clone()))
}

pub(in crate::ui) struct ToastView {
    shell: Entity<ShellApp>,

    /// The toast's data, kept while the card slides away on close.
    data: ToastData,
    version: u64,
    revision: u64,
    notice: Option<Notification>,

    /// How far the card has entered or left its surface.
    presence: ToastPresence,
    left: bool,

    /// The card rectangle on the toast's surface.
    card: Bounds<Pixels>,

    /// The viewport and surface size of the last resize request.
    sized: Option<(Size<Pixels>, Size<Pixels>)>,

    renderer: ToastRenderer,
    refraction: RefractionPaint,

    /// The compositor's blur behind the card on the fallback path.
    blur: CardBlur,
    _observe: Subscription,
}

impl ToastView {
    fn new(
        shell: Entity<ShellApp>,
        data: ToastData,
        version: u64,
        revision: u64,
        notice: Option<Notification>,
        layout: ToastLayout,
        observe: Subscription,
    ) -> Self {
        Self {
            shell,
            data,
            version,
            revision,
            notice,
            presence: ToastPresence::entering(Instant::now()),
            left: false,
            card: layout.card,
            sized: None,
            renderer: ToastRenderer::new(),
            refraction: RefractionPaint::frost(),
            blur: CardBlur::default(),
            _observe: observe,
        }
    }

    /// The card's rectangle on the toast's surface, which is also the
    /// surface's input region.
    #[cfg(test)]
    pub(in crate::ui) fn card(&self) -> Option<Bounds<gpui::Pixels>> {
        Some(self.card)
    }

    /// Finish the entrance at once, so a scenario can measure the card.
    #[cfg(test)]
    pub(in crate::ui) fn settle_entrance(&mut self) {
        self.presence = ToastPresence::visible(Instant::now() - std::time::Duration::from_secs(1));
        self.left = false;
    }

    /// Finish the exit at once, so a scenario can check the surface closes.
    #[cfg(test)]
    pub(in crate::ui) fn finish_exit(&mut self) {
        let past = Instant::now() - std::time::Duration::from_secs(1);
        let mut presence = ToastPresence::entering(past);
        presence.turn(0., past, std::time::Duration::from_millis(1));
        self.presence = presence;
        self.left = false;
    }
}

impl Render for ToastView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let (tokens, material_manager, current, revision) = {
            let shell = self.shell.read(cx);
            let tokens = shell.surface_tokens(NAMESPACE, None, window);
            let current = shell.notification_toast.current().cloned();
            let revision = shell.notification_toast.revision();
            (tokens, shell.uses_material_manager(), current, revision)
        };
        let motion = ToastMotion::new(&tokens);
        match current {
            Some(entry) if revision != self.revision => {
                self.data = entry.data;
                self.version = entry.version;
                self.revision = revision;
                self.notice = self.shell.read(cx).notification_toast_notice.clone();
                self.presence = ToastPresence::entering(now);
                self.left = false;
            }
            Some(_) => {
                self.presence.turn(1., now, motion.duration);
                self.left = false;
            }
            None => {
                self.presence.turn(0., now, motion.duration);
            }
        }
        let presence = self.presence.at(now, motion.duration);
        if presence != self.presence.target() {
            window.request_animation_frame();
        } else if self.presence.leaving() && !self.left {
            self.left = true;
            let shell = self.shell.clone();
            let toast = window.window_handle();
            cx.spawn(async move |_, cx| {
                shell.update(cx, |shell, cx| shell.finish_notification_toast(toast, cx))
            })
            .detach();
        }

        let layout = ToastLayout::new(&self.data, &tokens);
        self.card = layout.card;
        let surface = layout.surface;
        let viewport = window.viewport_size();
        if self.sized != Some((viewport, surface)) {
            self.sized = Some((viewport, surface));
            if surface != viewport {
                window.resize(surface);
            }
        }

        let pose = motion.pose(presence, self.presence.leaving(), TOAST_TRAVEL);

        // The material manager owns blur and refraction on the main path.
        // The fallback asks the compositor for its own blur and refraction
        // behind the card.
        let in_place = presence == 1. && viewport == surface;
        let mut refraction = None;
        if material_manager {
            self.blur.sync(None, None, BlurMask::Empty);
            self.shell
                .read(cx)
                .configure_surface(window, &tokens, false);
        } else {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
            let placement = if in_place
                && materials::glass_window_background(&tokens)
                    == WindowBackgroundAppearance::Blurred
            {
                window.display(cx).and_then(|display| {
                    let output = display.uuid().ok()?;
                    let logical = self.shell.read(cx).logical_display_size(&*display);
                    let width = f32::from(surface.width);
                    let height = f32::from(surface.height);
                    Some(BlurPlacement {
                        output,
                        x: (f32::from(logical.width) - TOAST_RIGHT - width).round() as i32,
                        y: TOAST_TOP.round() as i32,
                        width: width.round() as i32,
                        height: height.round() as i32,
                    })
                })
            } else {
                None
            };
            let mask = if in_place {
                toast_blur_mask(self.card, &tokens)
            } else {
                BlurMask::Empty
            };
            let socket = self.shell.read(cx).display_socket.clone();
            self.blur.sync(socket.as_ref(), placement, mask);
            let backdrop = if in_place && pose.offset_x == 0. && pose.opacity == 1. {
                self.shell.read(cx).refraction_backdrop(NAMESPACE, &tokens)
            } else {
                None
            };
            refraction = self.refraction.image(
                backdrop,
                toast_card_shape(self.card, &tokens),
                surface,
                &tokens,
                window,
                cx,
            );
        }

        let id = self.notice.as_ref().map(|notice| notice.id().clone());
        let version = self.version;
        let opener = self.shell.clone();
        let id_for_open = id.clone();
        let on_open = move |_window: &mut Window, cx: &mut gpui::App| {
            let Some(id) = id_for_open.clone() else {
                return;
            };
            let shell = opener.clone();
            cx.defer(move |cx| {
                shell.update(cx, |shell, cx| {
                    shell.activate_notification_toast(&id, version, cx)
                })
            });
        };
        let actor = self.shell.clone();
        let id_for_action = id;
        let on_action = move |key: &str, _window: &mut Window, cx: &mut gpui::App| {
            let Some(id) = id_for_action.clone() else {
                return;
            };
            let shell = actor.clone();
            let key = key.to_owned();
            cx.defer(move |cx| {
                shell.update(cx, |shell, cx| {
                    let matches = shell
                        .notification_toast
                        .current()
                        .is_some_and(|entry| entry.version == version)
                        && shell
                            .notification_toast_notice
                            .as_ref()
                            .is_some_and(|notice| notice.id() == &id);
                    if matches {
                        shell.close_notification_toast(cx);
                        shell.invoke_notification_action(id.clone(), version, key, cx);
                    }
                });
            });
        };
        let closer = self.shell.clone();
        let on_dismiss = move |_window: &mut Window, cx: &mut gpui::App| {
            let shell = closer.clone();
            cx.defer(move |cx| shell.update(cx, |shell, cx| shell.close_notification_toast(cx)));
        };
        let mut renderer = self.renderer;
        let toast = renderer.render(
            ToastFrame {
                data: &self.data,
                pose,
            },
            &tokens,
            cx,
            on_open,
            on_action,
            on_dismiss,
        );
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .children(refraction.map(materials::refraction_layer))
            .child(toast)
    }
}

fn toast_card_shape(card: Bounds<Pixels>, tokens: &Tokens) -> Card {
    Card {
        left: f32::from(card.left()),
        top: f32::from(card.top()),
        width: f32::from(card.size.width),
        height: f32::from(card.size.height),
        radius: tokens.radii.container,
        pointer: None,
    }
}

fn toast_blur_mask(card: Bounds<Pixels>, tokens: &Tokens) -> BlurMask {
    BlurMask::Outline(
        toast_card_shape(card, tokens)
            .outline()
            .into_iter()
            .map(|[x, y]| point(px(x), px(y)))
            .collect(),
    )
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use crate::domain::NotificationId;
    use crate::services::dock::{DockApp, DockWindow};

    #[test]
    fn test_ui_toast_notification_target_uses_desktop_entry_and_prefers_focused_window()
    -> Result<()> {
        // -- Setup & Fixtures
        let notice = Notification::new(NotificationId::new("Editor", 1), "Other", "Saved", "")
            .with_desktop_entry("org.test.Editor.desktop");
        let app = DockApp {
            key: "org.test.Editor".to_owned(),
            name: "Editor".to_owned(),
            desktop_entry: Some("org.test.Editor".to_owned()),
            windows: vec![
                DockWindow {
                    address: "0x1".to_owned(),
                },
                DockWindow {
                    address: "0x2".to_owned(),
                },
            ],
        };
        let focused = WindowId::new("0x2".to_owned());

        // -- Exec
        let target = notification_target(&notice, &[app], Some(&focused));

        // -- Check
        assert_eq!(target, Some(focused));

        Ok(())
    }

    #[test]
    fn test_ui_toast_notification_target_skips_unknown_or_ambiguous_apps() -> Result<()> {
        // -- Setup & Fixtures
        let notice = Notification::new(NotificationId::new("Editor", 1), "Editor", "Saved", "");
        let app = |key: &str| DockApp {
            key: key.to_owned(),
            name: "Editor".to_owned(),
            desktop_entry: None,
            windows: vec![DockWindow {
                address: "0x1".to_owned(),
            }],
        };

        // -- Exec
        let unknown = notification_target(&notice, &[], None);
        let ambiguous = notification_target(&notice, &[app("first"), app("second")], None);

        // -- Check
        assert_eq!(unknown, None);
        assert_eq!(ambiguous, None);

        Ok(())
    }
}

// endregion: --- Tests
