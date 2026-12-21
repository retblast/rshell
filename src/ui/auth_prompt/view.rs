//! Meniscus-backed view for the unified authentication prompt.

use std::sync::{Arc, Mutex, PoisonError};

use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};

use crate::services::auth_prompt::{AuthKind, AuthPromptQueue, AuthRequestView, Secret};
use crate::theme::{Tokens, materials};

/// Compact drop-down prompt anchored to the center of the top bar.
pub struct AuthPromptView {
    queue: Arc<Mutex<AuthPromptQueue>>,
    input: String,
    previous_focus: Option<gpui::FocusHandle>,
    focus_handle: gpui::FocusHandle,
}

impl AuthPromptView {
    /// Creates a new prompt view bound to the shared [`AuthPromptQueue`].
    pub fn new(queue: Arc<Mutex<AuthPromptQueue>>, cx: &mut Context<Self>) -> Self {
        Self {
            queue,
            input: String::new(),
            previous_focus: None,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Captures the active focus handle when opening the prompt and grabs focus.
    pub fn grab_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.previous_focus.is_none() {
            self.previous_focus = window.focused(cx);
        }
        window.focus(&self.focus_handle, cx);
    }

    /// Restores the previously focused element after closing the prompt.
    pub fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.previous_focus.take() {
            window.focus(&prev, cx);
        }
    }

    /// Submits the current passphrase/password and zeroes the local buffer.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let secret = Secret::new(std::mem::take(&mut self.input));
        let submitted = self.lock_queue().submit_active(secret);
        if submitted {
            self.restore_focus(window, cx);
            cx.notify();
        }
    }

    /// Cancels the active request and zeroes the local buffer.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_input();
        if self.lock_queue().cancel_active() {
            self.restore_focus(window, cx);
            cx.notify();
        }
    }

    fn clear_input(&mut self) {
        // SAFETY: Overwriting UTF-8 bytes with 0x00 preserves valid UTF-8.
        let bytes = unsafe { self.input.as_bytes_mut() };
        for byte in bytes {
            *byte = 0;
        }
        self.input.clear();
    }

    fn lock_queue(&self) -> std::sync::MutexGuard<'_, AuthPromptQueue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn active_request(&self) -> Option<AuthRequestView> {
        self.lock_queue().active()
    }
}

impl Drop for AuthPromptView {
    fn drop(&mut self) {
        self.clear_input();
    }
}

impl Render for AuthPromptView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(req) = self.active_request() else {
            return div();
        };

        let tokens = cx.global::<Tokens>();
        let (title, message, submit_label, identity_line) = match &req.kind {
            AuthKind::Polkit {
                action_id,
                message,
                identity,
                ..
            } => (
                "Authentication required",
                message.clone(),
                "Authenticate",
                Some(format!("Identity: {identity} · {action_id}")),
            ),
            AuthKind::SshAskpass { prompt } => ("SSH passphrase", prompt.clone(), "Unlock", None),
        };

        let masked = "•".repeat(self.input.chars().count());
        let queue_badge = if req.queue_len > 1 {
            Some(format!("1 of {}", req.queue_len))
        } else {
            None
        };

        let mut header_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(title),
            );

        if let Some(badge) = queue_badge {
            header_row = header_row.child(
                div()
                    .text_xs()
                    .text_color(materials::to_rgba(tokens.text.frost_2))
                    .child(badge),
            );
        }

        let mut card = div()
            .w(px(380.0))
            .p(px(16.0))
            .gap(px(12.0))
            .flex()
            .flex_col()
            .rounded(px(tokens.radii.container))
            .bg(materials::to_rgba(tokens.frost.background))
            .border_1()
            .border_color(materials::to_rgba(tokens.hairline))
            .text_color(materials::to_rgba(tokens.frost.text))
            .track_focus(&self.focus_handle)
            .child(header_row)
            .child(
                div()
                    .text_xs()
                    .text_color(materials::to_rgba(tokens.text.frost_2))
                    .child(message),
            );

        if let Some(identity) = identity_line {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(materials::to_rgba(tokens.text.frost_2))
                    .child(identity),
            );
        }

        card = card.child(
            div()
                .h(px(34.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(tokens.radii.field))
                .bg(materials::to_rgba(tokens.selection.fill))
                .border_1()
                .border_color(materials::to_rgba(tokens.focus.color))
                .child(masked),
        );

        if let Some(err) = req.error {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(materials::to_rgba(tokens.colors.danger))
                    .child(err),
            );
        }

        card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(materials::to_rgba(tokens.text.frost_2))
                        .child("Enter submit · Esc cancel"),
                )
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(tokens.radii.button))
                        .child("Cancel"),
                )
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(tokens.radii.button))
                        .bg(materials::to_rgba(tokens.accent))
                        .child(submit_label),
                ),
        )
    }
}
