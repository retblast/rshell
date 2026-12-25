//! Unified authentication prompt state machine for Polkit and SSH askpass.
//!
//! Secrets stay inside [`Secret`] values whose `Debug` output is redacted and
//! whose backing buffer is overwritten with zeros on [`Drop`].

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{Ordering, compiler_fence};

use async_channel::{Receiver, Sender, bounded};
use serde::{Deserialize, Serialize};

/// Opaque identifier for a queued authentication prompt request.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct AuthRequestId(pub u64);

/// A sensitive passphrase or password kept redacted and zeroed on drop.
pub struct Secret {
    inner: String,
}

impl Secret {
    /// Wraps a secret string.
    pub fn new(inner: impl Into<String>) -> Self {
        Self {
            inner: inner.into(),
        }
    }

    /// Exposes the secret strictly at the agent or askpass boundary.
    pub fn expose(&self) -> &str {
        &self.inner
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        zero_string(&mut self.inner);
    }
}

/// Overwrite a byte slice with zeros without letting the optimizer drop the
/// writes.
pub fn zero_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: `byte` is a valid, uniquely borrowed byte within `bytes`.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Overwrite a string's bytes with zeros without letting the optimizer drop
/// the writes, then clear its length.
pub fn zero_string(value: &mut String) {
    // SAFETY: Overwriting UTF-8 bytes with ASCII zero (0x00) preserves valid UTF-8.
    zero_bytes(unsafe { value.as_bytes_mut() });
    value.clear();
}

/// Wire payload sent by `rshell --pinentry` over the local command socket.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PinentryRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    pub prompt: Option<String>,
    pub error: Option<String>,
    pub ok_label: Option<String>,
    pub cancel_label: Option<String>,
    pub keyinfo: Option<String>,
}

/// Source and metadata for an authentication prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthKind {
    Polkit {
        action_id: String,
        message: String,
        identity: String,
        prompt: String,
        echo: bool,
    },
    SshAskpass {
        prompt: String,
    },
    Pinentry(PinentryRequest),
}

/// Read-only view of an active request safe for UI rendering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthRequestView {
    pub id: AuthRequestId,
    pub kind: AuthKind,
    pub error: Option<String>,
    pub info: Option<String>,
    pub queue_len: usize,
}

/// Outcome delivered back to a waiting Polkit helper or SSH askpass client.
#[derive(Debug)]
pub enum AuthReply {
    Submit(Secret),
    Cancel,
    Shutdown,
}

/// Events sent from the Polkit worker thread to the GPUI thread.
#[derive(Debug)]
pub enum AuthWorkerEvent {
    /// Show a prompt and send the user's answer on `reply_tx`.
    Prompt {
        cookie: String,
        kind: AuthKind,
        reply_tx: Sender<AuthReply>,
    },
    /// Show an error message on the active request for `cookie`.
    Error { cookie: String, message: String },
    /// Show an informational message on the active request for `cookie`.
    Info { cookie: String, message: String },
    /// Cancel or finish any pending request for `cookie`.
    Finish { cookie: String },
}

struct PendingRequest {
    id: AuthRequestId,
    cookie: Option<String>,
    kind: AuthKind,
    error: Option<String>,
    info: Option<String>,
    reply_tx: Sender<AuthReply>,
}

/// FIFO queue managing concurrent authentication prompts and lock deferral.
#[derive(Default)]
pub struct AuthPromptQueue {
    next_id: u64,
    locked: bool,
    queue: VecDeque<PendingRequest>,
}

impl AuthPromptQueue {
    /// Enqueues a new request and returns its ID and reply receiver.
    pub fn enqueue(&mut self, kind: AuthKind) -> (AuthRequestId, Receiver<AuthReply>) {
        let (reply_tx, reply_rx) = bounded(1);
        let id = self.enqueue_with_sender(None, kind, reply_tx);
        (id, reply_rx)
    }

    /// Enqueues a request whose reply goes to an existing sender.
    pub fn enqueue_with_sender(
        &mut self,
        cookie: Option<String>,
        kind: AuthKind,
        reply_tx: Sender<AuthReply>,
    ) -> AuthRequestId {
        self.next_id = self.next_id.wrapping_add(1);
        let id = AuthRequestId(self.next_id);
        self.queue.push_back(PendingRequest {
            id,
            cookie,
            kind,
            error: None,
            info: None,
            reply_tx,
        });
        id
    }

    /// Updates whether the session is locked. Prompts are hidden while locked.
    #[cfg(test)]
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }

    /// Returns whether the session is currently marked locked.
    #[cfg(test)]
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Returns the number of pending requests (including deferred ones).
    #[cfg(test)]
    pub fn queued_count(&self) -> usize {
        self.queue.len()
    }

    /// Returns the active prompt view, or `None` when empty or locked.
    pub fn active(&self) -> Option<AuthRequestView> {
        if self.locked {
            return None;
        }
        let front = self.queue.front()?;
        Some(AuthRequestView {
            id: front.id,
            kind: front.kind.clone(),
            error: front.error.clone(),
            info: front.info.clone(),
            queue_len: self.queue.len(),
        })
    }

    /// Submits a secret for the active request and advances the queue.
    pub fn submit_active(&mut self, secret: Secret) -> bool {
        if self.locked {
            return false;
        }
        let Some(request) = self.queue.pop_front() else {
            return false;
        };
        let _ = request.reply_tx.try_send(AuthReply::Submit(secret));
        true
    }

    /// Cancels the active request and advances the queue.
    pub fn cancel_active(&mut self) -> bool {
        let Some(request) = self.queue.pop_front() else {
            return false;
        };
        let _ = request.reply_tx.try_send(AuthReply::Cancel);
        true
    }

    /// Cancels a specific request by ID (active or queued).
    #[cfg(test)]
    pub fn cancel(&mut self, id: AuthRequestId) -> bool {
        let Some(index) = self.queue.iter().position(|req| req.id == id) else {
            return false;
        };
        let Some(request) = self.queue.remove(index) else {
            return false;
        };
        let _ = request.reply_tx.try_send(AuthReply::Cancel);
        true
    }

    /// Cancels all requests associated with `cookie`.
    pub fn cancel_cookie(&mut self, cookie: &str) -> bool {
        let mut removed = false;
        let mut kept = VecDeque::with_capacity(self.queue.len());
        while let Some(request) = self.queue.pop_front() {
            if request.cookie.as_deref() == Some(cookie) {
                let _ = request.reply_tx.try_send(AuthReply::Cancel);
                removed = true;
            } else {
                kept.push_back(request);
            }
        }
        self.queue = kept;
        removed
    }

    /// Sets inline error feedback on a request without dismissing it.
    pub fn set_error_for_id(&mut self, id: AuthRequestId, message: impl Into<String>) -> bool {
        let Some(request) = self.queue.iter_mut().find(|req| req.id == id) else {
            return false;
        };
        request.error = Some(message.into());
        true
    }

    /// Sets inline error feedback on the first request matching `cookie`.
    pub fn set_error_for_cookie(&mut self, cookie: &str, message: impl Into<String>) -> bool {
        let Some(request) = self
            .queue
            .iter_mut()
            .find(|req| req.cookie.as_deref() == Some(cookie))
        else {
            return false;
        };
        request.error = Some(message.into());
        true
    }

    /// Sets inline info feedback on the first request matching `cookie`.
    pub fn set_info_for_cookie(&mut self, cookie: &str, message: impl Into<String>) -> bool {
        let Some(request) = self
            .queue
            .iter_mut()
            .find(|req| req.cookie.as_deref() == Some(cookie))
        else {
            return false;
        };
        request.info = Some(message.into());
        true
    }

    /// Notifies all pending requests of shutdown and clears the queue.
    #[cfg(test)]
    pub fn shutdown(&mut self) {
        while let Some(request) = self.queue.pop_front() {
            let _ = request.reply_tx.try_send(AuthReply::Shutdown);
        }
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, Result};

    fn polkit_kind(message: &str) -> AuthKind {
        AuthKind::Polkit {
            action_id: "org.freedesktop.policykit.exec".to_owned(),
            message: message.to_owned(),
            identity: "retblast".to_owned(),
            prompt: "Password:".to_owned(),
            echo: false,
        }
    }

    #[test]
    fn test_services_auth_prompt_secret_debug_is_redacted() {
        let secret = Secret::new("not-a-real-secret");
        let rendered = format!("{secret:?}");
        assert_eq!(rendered, "Secret([redacted])");
        assert!(!rendered.contains("not-a-real-secret"));
    }

    #[test]
    fn test_services_auth_prompt_fifo_queueing_and_submit() -> Result<()> {
        let mut queue = AuthPromptQueue::default();
        let (id1, rx1) = queue.enqueue(polkit_kind("First"));
        let (id2, rx2) = queue.enqueue(AuthKind::SshAskpass {
            prompt: "Second".to_owned(),
        });

        assert_eq!(queue.queued_count(), 2);
        let active = queue.active().ok_or("Should have active request")?;
        assert_eq!(active.id, id1);
        assert_eq!(active.queue_len, 2);

        assert!(queue.submit_active(Secret::new("dummy-1")));
        match rx1.try_recv().map_err(Error::custom_from_err)? {
            AuthReply::Submit(secret) => assert_eq!(secret.expose(), "dummy-1"),
            other => return Err(Error::custom(format!("Unexpected reply: {other:?}"))),
        }

        let active = queue.active().ok_or("Should advance to second request")?;
        assert_eq!(active.id, id2);
        assert_eq!(active.queue_len, 1);

        assert!(queue.submit_active(Secret::new("dummy-2")));
        match rx2.try_recv().map_err(Error::custom_from_err)? {
            AuthReply::Submit(secret) => assert_eq!(secret.expose(), "dummy-2"),
            other => return Err(Error::custom(format!("Unexpected reply: {other:?}"))),
        }
        assert!(queue.active().is_none());
        Ok(())
    }

    #[test]
    fn test_services_auth_prompt_lock_defers_display_and_submit() {
        let mut queue = AuthPromptQueue::default();
        let (_id, _rx) = queue.enqueue(polkit_kind("Deferred"));
        queue.set_locked(true);

        assert!(queue.is_locked());
        assert!(queue.active().is_none());
        assert!(!queue.submit_active(Secret::new("dummy")));
        assert_eq!(queue.queued_count(), 1);

        queue.set_locked(false);
        assert!(queue.active().is_some());
    }

    #[test]
    fn test_services_auth_prompt_cancel_and_error_feedback() -> Result<()> {
        let mut queue = AuthPromptQueue::default();
        let (id1, rx1) = queue.enqueue(polkit_kind("One"));
        let (id2, rx2) = queue.enqueue(polkit_kind("Two"));

        assert!(queue.set_error_for_id(id1, "Incorrect password"));
        let active = queue.active().ok_or("Should remain active on error")?;
        assert_eq!(active.error.as_deref(), Some("Incorrect password"));

        assert!(queue.cancel(id2));
        assert!(matches!(
            rx2.try_recv().map_err(Error::custom_from_err)?,
            AuthReply::Cancel
        ));
        assert_eq!(queue.queued_count(), 1);

        assert!(queue.cancel_active());
        assert!(matches!(
            rx1.try_recv().map_err(Error::custom_from_err)?,
            AuthReply::Cancel
        ));
        assert_eq!(queue.queued_count(), 0);
        Ok(())
    }

    #[test]
    fn test_services_auth_prompt_cookie_cancel_and_feedback() -> Result<()> {
        let mut queue = AuthPromptQueue::default();
        let (tx, rx) = bounded(1);
        queue.enqueue_with_sender(Some("cookie-1".to_owned()), polkit_kind("Auth"), tx);

        assert!(queue.set_error_for_cookie("cookie-1", "Try again"));
        assert!(queue.set_info_for_cookie("cookie-1", "Checking"));
        let active = queue.active().ok_or("Should have active request")?;
        assert_eq!(active.error.as_deref(), Some("Try again"));
        assert_eq!(active.info.as_deref(), Some("Checking"));

        assert!(queue.cancel_cookie("cookie-1"));
        assert!(matches!(
            rx.try_recv().map_err(Error::custom_from_err)?,
            AuthReply::Cancel
        ));
        assert_eq!(queue.queued_count(), 0);
        Ok(())
    }

    #[test]
    fn test_services_auth_prompt_shutdown_clears_queue() -> Result<()> {
        let mut queue = AuthPromptQueue::default();
        let (_id1, rx1) = queue.enqueue(polkit_kind("Shutdown one"));
        let (_id2, rx2) = queue.enqueue(polkit_kind("Shutdown two"));

        queue.shutdown();
        assert!(matches!(
            rx1.try_recv().map_err(Error::custom_from_err)?,
            AuthReply::Shutdown
        ));
        assert!(matches!(
            rx2.try_recv().map_err(Error::custom_from_err)?,
            AuthReply::Shutdown
        ));
        assert_eq!(queue.queued_count(), 0);
        Ok(())
    }
}

// endregion: --- Tests
