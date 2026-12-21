//! Unified authentication prompt state machine for Polkit and SSH askpass.
//!
//! Secrets stay inside [`Secret`] values whose `Debug` output is redacted and
//! whose backing buffer is overwritten with zeros on [`Drop`].

use std::collections::VecDeque;
use std::fmt;
use std::sync::mpsc;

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

    /// Exposes the secret strictly at the agent/askpass boundary.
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
        // SAFETY: Overwriting UTF-8 bytes with ASCII zero (0x00) preserves valid UTF-8.
        let bytes = unsafe { self.inner.as_bytes_mut() };
        for byte in bytes {
            *byte = 0;
        }
        self.inner.clear();
    }
}

/// Source and metadata for an authentication prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthKind {
    Polkit {
        action_id: String,
        message: String,
        icon_name: Option<String>,
        identity: String,
    },
    SshAskpass {
        prompt: String,
    },
}

/// Read-only view of an active request safe for UI rendering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthRequestView {
    pub id: AuthRequestId,
    pub kind: AuthKind,
    pub error: Option<String>,
    pub queue_len: usize,
}

/// Outcome delivered back to the waiting Polkit agent or SSH askpass client.
#[derive(Debug)]
pub enum AuthReply {
    Submit(Secret),
    Cancel,
    Timeout,
    Shutdown,
}

struct PendingRequest {
    id: AuthRequestId,
    kind: AuthKind,
    error: Option<String>,
    reply_tx: mpsc::Sender<AuthReply>,
}

/// FIFO queue managing concurrent authentication prompts and lock deferral.
#[derive(Default)]
pub struct AuthPromptQueue {
    next_id: u64,
    locked: bool,
    queue: VecDeque<PendingRequest>,
}

impl AuthPromptQueue {
    /// Enqueues a new authentication request and returns its ID and reply receiver.
    pub fn enqueue(&mut self, kind: AuthKind) -> (AuthRequestId, mpsc::Receiver<AuthReply>) {
        self.next_id = self.next_id.wrapping_add(1);
        let id = AuthRequestId(self.next_id);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.queue.push_back(PendingRequest {
            id,
            kind,
            error: None,
            reply_tx,
        });
        (id, reply_rx)
    }

    /// Updates whether the session is locked. Prompts are hidden while locked.
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }

    /// Returns whether the session is currently marked locked.
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Returns the number of pending requests (including deferred ones while locked).
    pub fn queued_count(&self) -> usize {
        self.queue.len()
    }

    /// Returns the active prompt view, or `None` when empty or session is locked.
    pub fn active(&self) -> Option<AuthRequestView> {
        if self.locked {
            return None;
        }
        let front = self.queue.front()?;
        Some(AuthRequestView {
            id: front.id,
            kind: front.kind.clone(),
            error: front.error.clone(),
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
        let _ = request.reply_tx.send(AuthReply::Submit(secret));
        true
    }

    /// Cancels the active request and advances the queue.
    pub fn cancel_active(&mut self) -> bool {
        let Some(request) = self.queue.pop_front() else {
            return false;
        };
        let _ = request.reply_tx.send(AuthReply::Cancel);
        true
    }

    /// Cancels a specific request by ID (active or queued).
    pub fn cancel(&mut self, id: AuthRequestId) -> bool {
        let Some(index) = self.queue.iter().position(|req| req.id == id) else {
            return false;
        };
        let Some(request) = self.queue.remove(index) else {
            return false;
        };
        let _ = request.reply_tx.send(AuthReply::Cancel);
        true
    }

    /// Sets inline error feedback on a request without dismissing it.
    pub fn set_error(&mut self, id: AuthRequestId, message: impl Into<String>) -> bool {
        let Some(request) = self.queue.iter_mut().find(|req| req.id == id) else {
            return false;
        };
        request.error = Some(message.into());
        true
    }

    /// Times out the active request and advances the queue.
    pub fn timeout_active(&mut self) -> bool {
        let Some(request) = self.queue.pop_front() else {
            return false;
        };
        let _ = request.reply_tx.send(AuthReply::Timeout);
        true
    }

    /// Notifies all pending requests of shutdown and clears the queue.
    pub fn shutdown(&mut self) {
        while let Some(request) = self.queue.pop_front() {
            let _ = request.reply_tx.send(AuthReply::Shutdown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polkit_kind(message: &str) -> AuthKind {
        AuthKind::Polkit {
            action_id: "org.freedesktop.policykit.exec".to_string(),
            message: message.to_string(),
            icon_name: None,
            identity: "retblast".to_string(),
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
    fn test_services_auth_prompt_fifo_queueing_and_submit() -> Result<(), Box<dyn std::error::Error>> {
        let mut queue = AuthPromptQueue::default();
        let (id1, rx1) = queue.enqueue(polkit_kind("First"));
        let (id2, rx2) = queue.enqueue(AuthKind::SshAskpass {
            prompt: "Second".to_string(),
        });

        assert_eq!(queue.queued_count(), 2);
        let active = queue.active().ok_or("Should have active request")?;
        assert_eq!(active.id, id1);
        assert_eq!(active.queue_len, 2);

        assert!(queue.submit_active(Secret::new("dummy-1")));
        match rx1.try_recv()? {
            AuthReply::Submit(secret) => assert_eq!(secret.expose(), "dummy-1"),
            other => return Err(format!("Unexpected reply: {other:?}").into()),
        }

        let active = queue.active().ok_or("Should advance to second request")?;
        assert_eq!(active.id, id2);
        assert_eq!(active.queue_len, 1);

        assert!(queue.submit_active(Secret::new("dummy-2")));
        match rx2.try_recv()? {
            AuthReply::Submit(secret) => assert_eq!(secret.expose(), "dummy-2"),
            other => return Err(format!("Unexpected reply: {other:?}").into()),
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
    fn test_services_auth_prompt_cancel_and_error_feedback() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut queue = AuthPromptQueue::default();
        let (id1, rx1) = queue.enqueue(polkit_kind("One"));
        let (id2, rx2) = queue.enqueue(polkit_kind("Two"));

        assert!(queue.set_error(id1, "Incorrect password"));
        let active = queue.active().ok_or("Should remain active on error")?;
        assert_eq!(active.error.as_deref(), Some("Incorrect password"));

        assert!(queue.cancel(id2));
        assert!(matches!(rx2.try_recv()?, AuthReply::Cancel));
        assert_eq!(queue.queued_count(), 1);

        assert!(queue.cancel_active());
        assert!(matches!(rx1.try_recv()?, AuthReply::Cancel));
        assert_eq!(queue.queued_count(), 0);
        Ok(())
    }

    #[test]
    fn test_services_auth_prompt_timeout_and_shutdown() -> Result<(), Box<dyn std::error::Error>> {
        let mut queue = AuthPromptQueue::default();
        let (_id1, rx1) = queue.enqueue(polkit_kind("Timeout me"));
        let (_id2, rx2) = queue.enqueue(polkit_kind("Shutdown me"));

        assert!(queue.timeout_active());
        assert!(matches!(rx1.try_recv()?, AuthReply::Timeout));

        queue.shutdown();
        assert!(matches!(rx2.try_recv()?, AuthReply::Shutdown));
        assert_eq!(queue.queued_count(), 0);
        Ok(())
    }
}
