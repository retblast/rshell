//! Unified authentication prompt: the interactive view and its frost panel.

use gpui::{
    Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, Window, div,
    prelude::*, px,
};

use crate::services::auth_prompt::{AuthKind, AuthRequestId, Secret, zero_string};
use crate::theme::{Tokens, button, materials};
use crate::ui::emerge;
use crate::ui::shell::{AUTH_PROMPT_NAMESPACE, ShellApp};

/// Layer-shell panel host for the unified authentication prompt.
pub struct AuthPromptWindow {
    shell: Entity<ShellApp>,
    pub(in crate::ui) motion: emerge::Emerge,
    page: Entity<AuthPromptView>,
}

impl AuthPromptWindow {
    pub(in crate::ui) fn new(
        shell: Entity<ShellApp>,
        motion: emerge::Emerge,
        page: Entity<AuthPromptView>,
    ) -> Self {
        Self {
            shell,
            motion,
            page,
        }
    }
}

impl emerge::EmergeView for AuthPromptWindow {
    fn motion(&mut self) -> &mut emerge::Emerge {
        &mut self.motion
    }
}

impl Render for AuthPromptWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = self
            .shell
            .read(cx)
            .surface_tokens(AUTH_PROMPT_NAMESPACE, None, window);
        self.motion.finish_popup(&self.shell, window, &tokens, cx);
        let content = emerge::frost_surface(&tokens, cx)
            .p(px(tokens.spacing.panel_padding))
            .flex()
            .flex_col()
            .child(self.page.clone());
        let backdrop = self
            .shell
            .read(cx)
            .refraction_backdrop(AUTH_PROMPT_NAMESPACE, &tokens);
        self.motion
            .panel(window, &tokens, &self.shell, content, backdrop, cx)
    }
}

/// Interactive prompt view for Polkit authorization and SSH passphrases.
pub struct AuthPromptView {
    shell: Entity<ShellApp>,
    input: String,
    active_id: Option<AuthRequestId>,
    focus_handle: FocusHandle,
    focused_once: bool,
}

impl AuthPromptView {
    pub(in crate::ui) fn new(shell: Entity<ShellApp>, cx: &mut Context<Self>) -> Self {
        Self {
            shell,
            input: String::new(),
            active_id: None,
            focus_handle: cx.focus_handle(),
            focused_once: false,
        }
    }

    /// Submits the current secret and zeroes the local buffer.
    pub(in crate::ui) fn submit(&mut self, cx: &mut Context<Self>) {
        let secret = Secret::new(std::mem::take(&mut self.input));
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            shell.update(cx, |shell, cx| shell.submit_auth_prompt(secret, cx));
        });
        cx.notify();
    }

    /// Cancels the active request and zeroes the local buffer.
    pub(in crate::ui) fn cancel(&mut self, cx: &mut Context<Self>) {
        zero_string(&mut self.input);
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            shell.update(cx, |shell, cx| shell.cancel_auth_prompt(cx));
        });
        cx.notify();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if key.eq_ignore_ascii_case("escape") {
            self.cancel(cx);
        } else if key.eq_ignore_ascii_case("enter") {
            self.submit(cx);
        } else if key.eq_ignore_ascii_case("backspace") {
            if let Some(ch) = self.input.pop() {
                let mut erased = ch.to_string();
                zero_string(&mut erased);
                cx.notify();
            }
        } else if !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && let Some(text) = &event.keystroke.key_char
        {
            self.input.push_str(text);
            cx.notify();
        }
    }

    fn field_box(&self, tokens: &Tokens, echo: bool, placeholder: &str) -> impl IntoElement {
        let (_, ink, ink_2) = materials::frost_palette(tokens);
        let display = if self.input.is_empty() {
            placeholder.to_owned()
        } else if echo {
            self.input.clone()
        } else {
            "\u{2022}".repeat(self.input.chars().count())
        };
        let text_color = if self.input.is_empty() { ink_2 } else { ink };
        let focus_color = materials::to_rgba(tokens.focus.color);
        div()
            .w_full()
            .min_h(px(34.0))
            .px_3()
            .flex()
            .items_center()
            .rounded(px(tokens.radii.field))
            .border_1()
            .border_color(focus_color)
            .text_color(text_color)
            .child(display)
    }
}

impl Focusable for AuthPromptView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Drop for AuthPromptView {
    fn drop(&mut self) {
        zero_string(&mut self.input);
    }
}

impl Render for AuthPromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_once {
            self.focused_once = true;
            window.focus(&self.focus_handle, cx);
        }

        let Some(request) = self.shell.read(cx).active_auth_request() else {
            if self.active_id.take().is_some() {
                zero_string(&mut self.input);
            }
            return div().into_any_element();
        };

        if self.active_id != Some(request.id) {
            zero_string(&mut self.input);
            self.active_id = Some(request.id);
        }

        let tokens = self
            .shell
            .read(cx)
            .surface_tokens(AUTH_PROMPT_NAMESPACE, None, window);
        let (_, ink, ink_2) = materials::frost_palette(&tokens);
        let (title, message, field_label, submit_label, cancel_label, echo, identity_line) =
            match &request.kind {
                AuthKind::Polkit {
                    action_id,
                    message,
                    identity,
                    prompt,
                    echo,
                } => (
                    "Authentication required".to_owned(),
                    message.clone(),
                    prompt.clone(),
                    "Authenticate".to_owned(),
                    "Cancel".to_owned(),
                    *echo,
                    Some(format!("Identity: {identity} \u{00b7} {action_id}")),
                ),
                AuthKind::SshAskpass { prompt } => (
                    "SSH passphrase".to_owned(),
                    prompt.clone(),
                    "Passphrase".to_owned(),
                    "Unlock".to_owned(),
                    "Cancel".to_owned(),
                    false,
                    None,
                ),
                AuthKind::Pinentry(req) => (
                    req.title
                        .clone()
                        .unwrap_or_else(|| "Key passphrase".to_owned()),
                    req.description.clone().unwrap_or_default(),
                    req.prompt
                        .clone()
                        .unwrap_or_else(|| "Passphrase:".to_owned()),
                    req.ok_label.clone().unwrap_or_else(|| "Unlock".to_owned()),
                    req.cancel_label
                        .clone()
                        .unwrap_or_else(|| "Cancel".to_owned()),
                    false,
                    req.keyinfo.clone().map(|info| format!("Key: {info}")),
                ),
            };

        let mut root = div()
            .id("auth-prompt-view")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|view, event, _window, cx| view.handle_key_down(event, cx)))
            .flex()
            .flex_col()
            .gap_3()
            .text_color(ink);

        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            );
        if request.queue_len > 1 {
            header = header.child(
                div()
                    .text_size(px(12.0))
                    .text_color(ink_2)
                    .child(format!("1 of {}", request.queue_len)),
            );
        }
        root = root.child(header);
        if !message.is_empty() {
            root = root.child(div().text_size(px(13.0)).text_color(ink_2).child(message));
        }

        if let Some(identity) = identity_line {
            root = root.child(div().text_size(px(11.0)).text_color(ink_2).child(identity));
        }

        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(ink_2)
                        .child(field_label),
                )
                .child(self.field_box(&tokens, echo, "Enter password")),
        );

        if let Some(info) = request.info {
            root = root.child(div().text_size(px(12.0)).text_color(ink_2).child(info));
        }

        if let Some(error) = request.error {
            let danger_tokens = tokens.for_failure();
            let danger = materials::to_rgba(danger_tokens.colors.danger);
            root = root.child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(danger)
                    .child(error),
            );
        }

        let on_cancel = cx.listener(|view, _, _, cx| view.cancel(cx));
        let on_submit = cx.listener(|view, _, _, cx| view.submit(cx));
        let cancel_btn = button::button(
            "auth-cancel",
            cancel_label,
            "Cancel authentication",
            None,
            true,
            &tokens,
            on_cancel,
        );
        let submit_btn = button::button(
            "auth-submit",
            submit_label.clone(),
            submit_label,
            None,
            true,
            &tokens,
            on_submit,
        );

        root.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(ink_2)
                        .child("Enter submit \u{00b7} Esc cancel"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(cancel_btn)
                        .child(submit_btn),
                ),
        )
        .into_any_element()
    }
}
