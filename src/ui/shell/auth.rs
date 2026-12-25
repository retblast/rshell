//! Unified authentication prompt lifecycle, Polkit bridge, and SSH askpass.

use gpui::{AppContext, Bounds, Context, WindowBounds, WindowOptions, point, px, size};
use log::warn;

use crate::services::auth_prompt::{
    AuthKind, AuthReply, AuthRequestView, AuthWorkerEvent, PinentryRequest, Secret,
};
use crate::services::polkit_agent;
use crate::ui::auth_prompt::{AuthPromptView, AuthPromptWindow};
use crate::ui::emerge;
use crate::ui::osd::{Mishap, mishap};
use crate::ui::shell::{AUTH_PROMPT_NAMESPACE, DeferredWindowRequest, ShellApp, defer_window_open};

impl ShellApp {
    /// Starts the background Polkit authentication agent in live sessions.
    pub(super) fn start_polkit_agent(&mut self, cx: &mut Context<Self>) {
        if self.offline_mode {
            return;
        }
        let (tx, rx) = async_channel::bounded(16);
        match polkit_agent::start(tx) {
            Ok(handle) => {
                self.polkit_agent = Some(handle);
                cx.spawn(async move |weak, cx| {
                    while let Ok(event) = rx.recv().await {
                        if weak
                            .update(cx, |shell, cx| shell.handle_auth_worker_event(event, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => {
                warn!("could not start Polkit authentication agent: {error}");
            }
        }
    }

    pub(in crate::ui) fn active_auth_request(&self) -> Option<AuthRequestView> {
        self.auth_queue.active()
    }

    /// Handles a request from `rshell --ssh-askpass` over the command socket.
    pub(in crate::ui) fn enqueue_ssh_askpass(
        &mut self,
        prompt: String,
        reply_tx: std::sync::mpsc::Sender<String>,
        cx: &mut Context<Self>,
    ) {
        let (_id, reply_rx) = self.auth_queue.enqueue(AuthKind::SshAskpass { prompt });
        cx.spawn(async move |_weak, _cx| {
            let reply = reply_rx.recv().await.unwrap_or(AuthReply::Shutdown);
            let response = match reply {
                AuthReply::Submit(secret) => secret.expose().to_owned(),
                AuthReply::Cancel => "error: cancelled".to_owned(),
                AuthReply::Shutdown => "error: shutdown".to_owned(),
            };
            let _ = reply_tx.send(response);
        })
        .detach();
        self.sync_auth_prompt_window(cx);
        cx.notify();
    }

    /// Handles a request from `rshell --pinentry` over the command socket.
    pub(in crate::ui) fn enqueue_pinentry(
        &mut self,
        payload: &str,
        reply_tx: std::sync::mpsc::Sender<String>,
        cx: &mut Context<Self>,
    ) {
        let request: PinentryRequest = match serde_json::from_str(payload) {
            Ok(req) => req,
            Err(error) => {
                let _ = reply_tx.send(format!("error: invalid pinentry payload: {error}"));
                return;
            }
        };
        let initial_error = request.error.clone();
        let (id, reply_rx) = self.auth_queue.enqueue(AuthKind::Pinentry(request));
        if let Some(error) = initial_error {
            self.auth_queue.set_error_for_id(id, error);
        }
        cx.spawn(async move |_weak, _cx| {
            let reply = reply_rx.recv().await.unwrap_or(AuthReply::Shutdown);
            let response = match reply {
                AuthReply::Submit(secret) => secret.expose().to_owned(),
                AuthReply::Cancel => "error: cancelled".to_owned(),
                AuthReply::Shutdown => "error: shutdown".to_owned(),
            };
            let _ = reply_tx.send(response);
        })
        .detach();
        self.sync_auth_prompt_window(cx);
        cx.notify();
    }

    pub(in crate::ui) fn submit_auth_prompt(&mut self, secret: Secret, cx: &mut Context<Self>) {
        if self.auth_queue.submit_active(secret) {
            self.sync_auth_prompt_window(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn cancel_auth_prompt(&mut self, cx: &mut Context<Self>) {
        if self.auth_queue.cancel_active() {
            self.sync_auth_prompt_window(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn close_auth_prompt(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.auth_prompt_window_request.take() {
            request.cancel();
        }
        if let Some(window) = self.auth_prompt_window.take() {
            self.remove_popup(window, cx);
        }
    }

    pub(in crate::ui) fn retract_auth_prompt(&mut self, cx: &mut Context<Self>) {
        let timing = emerge::Timing::new(&self.tokens);
        if self.auth_prompt_window.is_none()
            || !emerge::retract::<AuthPromptWindow>(self.auth_prompt_window, false, timing, cx)
        {
            self.close_auth_prompt(cx);
        }
    }

    fn handle_auth_worker_event(&mut self, event: AuthWorkerEvent, cx: &mut Context<Self>) {
        match event {
            AuthWorkerEvent::Prompt {
                cookie,
                kind,
                reply_tx,
            } => {
                self.auth_queue
                    .enqueue_with_sender(Some(cookie), kind, reply_tx);
            }
            AuthWorkerEvent::Error { cookie, message } => {
                self.auth_queue.set_error_for_cookie(&cookie, message);
            }
            AuthWorkerEvent::Info { cookie, message } => {
                self.auth_queue.set_info_for_cookie(&cookie, message);
            }
            AuthWorkerEvent::Finish { cookie } => {
                self.auth_queue.cancel_cookie(&cookie);
            }
        }
        self.sync_auth_prompt_window(cx);
        cx.notify();
    }

    fn sync_auth_prompt_window(&mut self, cx: &mut Context<Self>) {
        if self.auth_queue.active().is_some() {
            if self.auth_prompt_window.is_none() && self.auth_prompt_window_request.is_none() {
                self.open_auth_prompt_window(cx);
            }
        } else {
            self.retract_auth_prompt(cx);
        }
    }

    fn open_auth_prompt_window(&mut self, cx: &mut Context<Self>) {
        let request = DeferredWindowRequest::default();
        self.auth_prompt_window_request = Some(request.clone());
        let shell_entity = cx.entity();
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(240.), px(120.)),
                size(px(400.), px(260.)),
            ))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Authentication".into()),
                ..Default::default()
            }),
            focus: true,
            ..Default::default()
        };
        let motion = self.overlay_motion(
            &mut options,
            AUTH_PROMPT_NAMESPACE,
            self.bar_target.as_ref().map(|target| target.display_id),
            true,
            None,
            cx,
        );
        defer_window_open(
            cx,
            request,
            "authentication prompt",
            options,
            move |_window, cx| {
                let page = cx.new(|cx| AuthPromptView::new(shell_entity.clone(), cx));
                cx.new(|_| AuthPromptWindow::new(shell_entity, motion, page))
            },
            move |shell, handle| {
                shell.auth_prompt_window = Some(handle);
                shell.auth_prompt_window_request = None;
            },
            move |shell| {
                shell.auth_prompt_window_request = None;
                shell.osd.fail(
                    Mishap::Open(mishap::Surface::AuthPrompt),
                    crate::Error::custom("could not open the authentication layer surface"),
                    &mut shell.failure_history,
                );
            },
        );
    }
}
