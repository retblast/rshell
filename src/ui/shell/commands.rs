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
            _ if command.starts_with("auth-askpass:") => {
                let prompt = command
                    .strip_prefix("auth-askpass:")
                    .unwrap_or_default()
                    .to_owned();
                let rx = {
                    let mut queue = self
                        .auth_queue
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let (_id, rx) = queue.enqueue(
                        crate::services::auth_prompt::AuthKind::SshAskpass { prompt },
                    );
                    rx
                };
                std::thread::spawn(move || {
                    let reply = rx
                        .recv()
                        .unwrap_or(crate::services::auth_prompt::AuthReply::Shutdown);
                    let response = match reply {
                        crate::services::auth_prompt::AuthReply::Submit(secret) => {
                            secret.expose().to_owned()
                        }
                        crate::services::auth_prompt::AuthReply::Cancel => {
                            "error: cancelled".to_owned()
                        }
                        crate::services::auth_prompt::AuthReply::Timeout => {
                            "error: timeout".to_owned()
                        }
                        crate::services::auth_prompt::AuthReply::Shutdown => {
                            "error: shutdown".to_owned()
                        }
                    };
                    let _ = reply_tx.send(response);
                });
                return;
            }
            _ => "error: unknown command".to_owned(),
        };
        let _ = reply_tx.send(result);
    }
}
