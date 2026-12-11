//! The count of unread notifications.

use std::sync::PoisonError;

use gpui_kit::Context;

use crate::domain::NotificationId;
use crate::services::dbus_notification::NotificationCommand;
use crate::ui::osd::Mishap;
use crate::ui::shell::ShellApp;

impl ShellApp {
    pub(in crate::ui) fn invoke_notification_action(
        &mut self,
        id: NotificationId,
        version: u64,
        key: String,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .notification_commands
            .as_ref()
            .ok_or_else(|| crate::Error::custom("notification worker is unavailable"))
            .and_then(|sender| {
                sender
                    .send(NotificationCommand::Invoke { id, version, key })
                    .map_err(crate::Error::custom_from_err)
            });
        if let Err(error) = result {
            self.osd
                .fail(Mishap::NotificationAction, error, &mut self.failure_history);
            cx.notify();
        }
    }

    /// Get the notification unread count.
    #[expect(clippy::disallowed_methods, reason = "legacy: lane 10")]
    pub fn notification_unread_count(&self) -> u32 {
        self.notification_coordinator
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .state()
            .unread_count()
    }
}
