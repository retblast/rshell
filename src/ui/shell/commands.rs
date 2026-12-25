//! Requests from the command socket.

use gpui::Context;

use crate::ui::shell::ShellApp;
use crate::ui::system_menu::MenuEntry;

impl ShellApp {
    /// Dispatch one local command request and send its bounded reply.
    pub(in crate::ui) fn dispatch_command_request(
        &mut self,
        command: &str,
        reply_tx: std::sync::mpsc::Sender<String>,
        cx: &mut Context<Self>,
    ) {
        let result = match command {
            "launcher" | "windows" => {
                self.toggle_launcher_with_reply(cx, Some(reply_tx), None, command == "windows");
                return;
            }
            "overview" => {
                self.toggle_overview_with_reply(cx, Some(reply_tx));
                return;
            }
            "menu" | "notifications" => {
                let entry = if command == "menu" {
                    MenuEntry::Controls
                } else {
                    MenuEntry::Notifications
                };
                self.toggle_keyboard_menu(entry, reply_tx, cx);
                return;
            }
            "clipboard" => {
                self.toggle_clipboard_command(reply_tx, cx);
                return;
            }
            "settings" => self.toggle_settings(cx),
            _ if let Some(prompt) = command.strip_prefix("auth-askpass:") => {
                self.enqueue_ssh_askpass(prompt.to_owned(), reply_tx, cx);
                return;
            }
            _ if let Some(payload) = command.strip_prefix("auth-pinentry:") => {
                self.enqueue_pinentry(payload, reply_tx, cx);
                return;
            }
            _ => "error: unknown command".to_owned(),
        };
        let _ = reply_tx.send(result);
    }
}
