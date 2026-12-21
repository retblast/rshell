//! Polkit authentication agent (`org.freedesktop.PolicyKit1.AuthenticationAgent`).
//!
//! Bridges D-Bus `BeginAuthentication` / `CancelAuthentication` requests into
//! the unified [`AuthPromptQueue`] without logging secrets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use zbus::interface;

use crate::services::auth_prompt::{AuthKind, AuthPromptQueue, AuthReply, AuthRequestId};

/// D-Bus object path where `rshell` registers its Polkit agent.
pub const POLKIT_AGENT_PATH: &str = "/org/rshell/PolicyKit1/AuthenticationAgent";

/// Shared handle to the Polkit agent's queued requests.
pub struct PolkitAgent {
    queue: Arc<Mutex<AuthPromptQueue>>,
    cookies: Arc<Mutex<HashMap<String, AuthRequestId>>>,
}

impl PolkitAgent {
    /// Creates a new Polkit agent wired to the shared [`AuthPromptQueue`].
    pub fn new(queue: Arc<Mutex<AuthPromptQueue>>) -> Self {
        Self {
            queue,
            cookies: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn lock_queue(&self) -> std::sync::MutexGuard<'_, AuthPromptQueue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_cookies(&self) -> std::sync::MutexGuard<'_, HashMap<String, AuthRequestId>> {
        self.cookies.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl PolkitAgent {
    /// Receives a Polkit authentication request and waits for the unified prompt.
    fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, zbus::zvariant::OwnedValue>)>,
    ) -> zbus::fdo::Result<()> {
        let identity = identities
            .first()
            .map(|(kind, _)| kind.clone())
            .unwrap_or_else(|| "unix-user".to_string());

        let icon = if icon_name.is_empty() {
            None
        } else {
            Some(icon_name)
        };

        let (id, rx) = self.lock_queue().enqueue(AuthKind::Polkit {
            action_id,
            message,
            icon_name: icon,
            identity,
        });
        self.lock_cookies().insert(cookie.clone(), id);

        let reply = rx.recv().unwrap_or(AuthReply::Shutdown);
        self.lock_cookies().remove(&cookie);

        match reply {
            AuthReply::Submit(_secret) => Ok(()),
            AuthReply::Cancel => Err(zbus::fdo::Error::AuthFailed(
                "Authentication cancelled".to_string(),
            )),
            AuthReply::Timeout => Err(zbus::fdo::Error::Timeout(
                "Authentication timed out".to_string(),
            )),
            AuthReply::Shutdown => Err(zbus::fdo::Error::Failed(
                "Authentication agent shutting down".to_string(),
            )),
        }
    }

    /// Cancels an in-flight Polkit request matching `cookie`.
    fn cancel_authentication(&self, cookie: String) -> zbus::fdo::Result<()> {
        let id = self.lock_cookies().remove(&cookie);
        if let Some(id) = id {
            let _ = self.lock_queue().cancel(id);
        }
        Ok(())
    }
}
