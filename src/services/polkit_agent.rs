//! Polkit authentication agent (`org.freedesktop.PolicyKit1.AuthenticationAgent`).
//!
//! Registers on the system bus on its own worker thread (`thread_name::POLKIT`)
//! and verifies every request through `polkit-agent-helper-1`. A request is
//! approved only when the helper exits with `SUCCESS`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use async_channel::Sender;
use async_process::{Command, Stdio as AsyncStdio};
use futures_lite::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use log::{debug, info, warn};
use zbus::zvariant::OwnedValue;
use zbus::{Connection, Proxy, interface};

use crate::services::auth_prompt::{AuthKind, AuthReply, AuthWorkerEvent, zero_string};
use crate::services::thread_name;
use crate::{Error, Result};

/// D-Bus object path where `rshell` registers its Polkit agent.
pub const POLKIT_AGENT_PATH: &str = "/org/rshell/PolicyKit1/AuthenticationAgent";

const POLKIT_DEST: &str = "org.freedesktop.PolicyKit1";
const POLKIT_AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const POLKIT_AUTHORITY_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";

const HELPER_CANDIDATES: &[&str] = &[
    "/run/wrappers/bin/polkit-agent-helper-1",
    "/usr/lib/polkit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
];

/// Parsed output line from `polkit-agent-helper-1`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HelperLine {
    PamPromptEchoOff(String),
    PamPromptEchoOn(String),
    PamErrorMsg(String),
    PamTextInfo(String),
    Success,
    Failure,
    Unknown(String),
}

/// Parses one line emitted on stdout by `polkit-agent-helper-1`.
pub fn parse_helper_line(line: &str) -> HelperLine {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed == "SUCCESS" {
        HelperLine::Success
    } else if trimmed == "FAILURE" {
        HelperLine::Failure
    } else if let Some(rest) = trimmed.strip_prefix("PAM_PROMPT_ECHO_OFF") {
        HelperLine::PamPromptEchoOff(rest.trim_start().to_owned())
    } else if let Some(rest) = trimmed.strip_prefix("PAM_PROMPT_ECHO_ON") {
        HelperLine::PamPromptEchoOn(rest.trim_start().to_owned())
    } else if let Some(rest) = trimmed.strip_prefix("PAM_ERROR_MSG") {
        HelperLine::PamErrorMsg(rest.trim_start().to_owned())
    } else if let Some(rest) = trimmed.strip_prefix("PAM_TEXT_INFO") {
        HelperLine::PamTextInfo(rest.trim_start().to_owned())
    } else {
        HelperLine::Unknown(trimmed.to_owned())
    }
}

/// Returns the first accessible `polkit-agent-helper-1` binary path.
pub async fn find_polkit_helper() -> Option<PathBuf> {
    for candidate in HELPER_CANDIDATES {
        let path = Path::new(candidate);
        if async_fs::metadata(path).await.is_ok() {
            return Some(path.to_path_buf());
        }
    }
    None
}

/// Metadata passed from `BeginAuthentication` into the helper runner.
#[derive(Clone, Debug)]
pub struct PolkitChallenge {
    pub action_id: String,
    pub message: String,
    pub identity: String,
    pub cookie: String,
}

/// Outcome of running `polkit-agent-helper-1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HelperOutcome {
    Authorized,
    Denied,
    Cancelled,
    Shutdown,
}

/// Runs `helper` for `challenge`, bridging prompts through `events`.
///
/// Returns `HelperOutcome::Authorized` only when the helper writes `SUCCESS`.
pub async fn run_helper(
    helper: &Path,
    challenge: &PolkitChallenge,
    events: &Sender<AuthWorkerEvent>,
) -> Result<HelperOutcome> {
    let mut child = Command::new(helper)
        .arg(&challenge.identity)
        .stdin(AsyncStdio::piped())
        .stdout(AsyncStdio::piped())
        .stderr(AsyncStdio::null())
        .spawn()?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| Error::custom("polkit helper stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::custom("polkit helper stdout unavailable"))?;

    let mut cookie_line = format!("{}\n", challenge.cookie);
    stdin.write_all(cookie_line.as_bytes()).await?;
    stdin.flush().await?;
    zero_string(&mut cookie_line);

    let mut lines = BufReader::new(stdout).lines();
    let mut outcome = HelperOutcome::Denied;

    while let Some(line) = futures_lite::StreamExt::next(&mut lines).await {
        let line = line?;
        match parse_helper_line(&line) {
            HelperLine::PamPromptEchoOff(prompt) => {
                match ask_ui(events, challenge, prompt, false).await {
                    AuthReply::Submit(secret) => {
                        let mut answer = format!("{}\n", secret.expose());
                        let write_res = stdin.write_all(answer.as_bytes()).await;
                        let flush_res = if write_res.is_ok() {
                            stdin.flush().await
                        } else {
                            Ok(())
                        };
                        zero_string(&mut answer);
                        write_res?;
                        flush_res?;
                    }
                    AuthReply::Cancel => {
                        outcome = HelperOutcome::Cancelled;
                        let _ = child.kill();
                        break;
                    }
                    AuthReply::Shutdown => {
                        outcome = HelperOutcome::Shutdown;
                        let _ = child.kill();
                        break;
                    }
                }
            }
            HelperLine::PamPromptEchoOn(prompt) => {
                match ask_ui(events, challenge, prompt, true).await {
                    AuthReply::Submit(response) => {
                        let mut answer = format!("{}\n", response.expose());
                        let write_res = stdin.write_all(answer.as_bytes()).await;
                        let flush_res = if write_res.is_ok() {
                            stdin.flush().await
                        } else {
                            Ok(())
                        };
                        zero_string(&mut answer);
                        write_res?;
                        flush_res?;
                    }
                    AuthReply::Cancel => {
                        outcome = HelperOutcome::Cancelled;
                        let _ = child.kill();
                        break;
                    }
                    AuthReply::Shutdown => {
                        outcome = HelperOutcome::Shutdown;
                        let _ = child.kill();
                        break;
                    }
                }
            }
            HelperLine::PamErrorMsg(message) => {
                let _ = events
                    .send(AuthWorkerEvent::Error {
                        cookie: challenge.cookie.clone(),
                        message,
                    })
                    .await;
            }
            HelperLine::PamTextInfo(message) => {
                let _ = events
                    .send(AuthWorkerEvent::Info {
                        cookie: challenge.cookie.clone(),
                        message,
                    })
                    .await;
            }
            HelperLine::Success => {
                outcome = HelperOutcome::Authorized;
                break;
            }
            HelperLine::Failure => {
                outcome = HelperOutcome::Denied;
                break;
            }
            HelperLine::Unknown(text) => {
                debug!("ignoring unknown polkit helper line: {text}");
            }
        }
    }

    let _ = child.status().await;
    let _ = events
        .send(AuthWorkerEvent::Finish {
            cookie: challenge.cookie.clone(),
        })
        .await;
    Ok(outcome)
}

async fn ask_ui(
    events: &Sender<AuthWorkerEvent>,
    challenge: &PolkitChallenge,
    prompt: String,
    echo: bool,
) -> AuthReply {
    let (reply_tx, reply_rx) = async_channel::bounded(1);
    let kind = AuthKind::Polkit {
        action_id: challenge.action_id.clone(),
        message: challenge.message.clone(),
        identity: challenge.identity.clone(),
        prompt: if prompt.is_empty() {
            "Password:".to_owned()
        } else {
            prompt
        },
        echo,
    };
    if events
        .send(AuthWorkerEvent::Prompt {
            cookie: challenge.cookie.clone(),
            kind,
            reply_tx,
        })
        .await
        .is_err()
    {
        return AuthReply::Shutdown;
    }

    reply_rx.recv().await.unwrap_or(AuthReply::Shutdown)
}

/// Keeps the background Polkit worker alive until dropped.
pub struct PolkitAgentHandle {
    stop: Arc<AtomicBool>,
}

impl Drop for PolkitAgentHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct PolkitDbusAgent {
    events: Sender<AuthWorkerEvent>,
}

#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl PolkitDbusAgent {
    async fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> zbus::fdo::Result<()> {
        let Some(helper) = find_polkit_helper().await else {
            warn!("polkit-agent-helper-1 not found; denying authentication request");
            return Err(zbus::fdo::Error::AuthFailed(
                "Polkit authentication helper is not installed".to_owned(),
            ));
        };

        let identity = extract_identity(&identities);
        let challenge = PolkitChallenge {
            action_id,
            message,
            identity,
            cookie,
        };

        match run_helper(&helper, &challenge, &self.events).await {
            Ok(HelperOutcome::Authorized) => Ok(()),
            Ok(HelperOutcome::Denied) => Err(zbus::fdo::Error::AuthFailed(
                "Authentication failed".to_owned(),
            )),
            Ok(HelperOutcome::Cancelled) => Err(zbus::fdo::Error::AuthFailed(
                "Authentication cancelled".to_owned(),
            )),
            Ok(HelperOutcome::Shutdown) => Err(zbus::fdo::Error::Failed(
                "Authentication agent shutting down".to_owned(),
            )),
            Err(error) => {
                warn!("polkit helper failed: {error}");
                Err(zbus::fdo::Error::Failed(error.to_string()))
            }
        }
    }

    async fn cancel_authentication(&self, cookie: String) -> zbus::fdo::Result<()> {
        let _ = self.events.send(AuthWorkerEvent::Finish { cookie }).await;
        Ok(())
    }
}

fn extract_identity(identities: &[(String, HashMap<String, OwnedValue>)]) -> String {
    if let Some((_kind, details)) = identities.first()
        && let Some(uid_val) = details.get("uid")
        && let Ok(uid) = u32::try_from(uid_val)
    {
        if uid == rustix::process::geteuid().as_raw()
            && let Ok(user) = std::env::var("USER").or_else(|_| std::env::var("LOGNAME"))
            && !user.is_empty()
        {
            return user;
        }
        if uid == 0 {
            return "root".to_owned();
        }
        return uid.to_string();
    }
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "root".to_owned())
}

/// Starts the Polkit authentication agent worker thread.
///
/// If the system bus or `polkitd` is unavailable, the worker logs a warning
/// and exits without disturbing the rest of the shell.
pub fn start(events: Sender<AuthWorkerEvent>) -> Result<PolkitAgentHandle> {
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();

    thread::Builder::new()
        .name(thread_name::POLKIT.into())
        .spawn(move || {
            if let Err(error) = async_io::block_on(run_agent(events, worker_stop)) {
                warn!("polkit agent stopped: {error}");
            }
        })?;

    Ok(PolkitAgentHandle { stop })
}

async fn run_agent(events: Sender<AuthWorkerEvent>, stop: Arc<AtomicBool>) -> Result<()> {
    let connection = Connection::system().await?;
    let agent = PolkitDbusAgent { events };
    connection
        .object_server()
        .at(POLKIT_AGENT_PATH, agent)
        .await?;

    let proxy = Proxy::new(
        &connection,
        POLKIT_DEST,
        POLKIT_AUTHORITY_PATH,
        POLKIT_AUTHORITY_IFACE,
    )
    .await?;

    let mut subject_details: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    subject_details.insert("pid", zbus::zvariant::Value::from(std::process::id()));
    subject_details.insert("start-time", zbus::zvariant::Value::from(0_u64));
    let subject = ("unix-process", subject_details);
    let locale = std::env::var("LC_MESSAGES")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_else(|_| "en_US.UTF-8".to_owned());

    proxy
        .call::<_, _, ()>(
            "RegisterAuthenticationAgent",
            &(&subject, locale.as_str(), POLKIT_AGENT_PATH),
        )
        .await?;
    info!("registered Polkit authentication agent at {POLKIT_AGENT_PATH}");

    while !stop.load(Ordering::Acquire) {
        async_io::Timer::after(std::time::Duration::from_millis(250)).await;
    }

    let _ = proxy
        .call::<_, _, ()>(
            "UnregisterAuthenticationAgent",
            &(&subject, POLKIT_AGENT_PATH),
        )
        .await;
    Ok(())
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_services_polkit_agent_parse_helper_line_all_variants() {
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_OFF Password: \n"),
            HelperLine::PamPromptEchoOff("Password: ".to_owned())
        );
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_ON Verification code:\n"),
            HelperLine::PamPromptEchoOn("Verification code:".to_owned())
        );
        assert_eq!(
            parse_helper_line("PAM_ERROR_MSG Authentication failure\n"),
            HelperLine::PamErrorMsg("Authentication failure".to_owned())
        );
        assert_eq!(
            parse_helper_line("PAM_TEXT_INFO Place finger on reader\n"),
            HelperLine::PamTextInfo("Place finger on reader".to_owned())
        );
        assert_eq!(parse_helper_line("SUCCESS\n"), HelperLine::Success);
        assert_eq!(parse_helper_line("FAILURE\r\n"), HelperLine::Failure);
        assert_eq!(
            parse_helper_line("SOMETHING_ELSE"),
            HelperLine::Unknown("SOMETHING_ELSE".to_owned())
        );
    }

    #[test]
    fn test_services_polkit_agent_extract_identity_prefers_username_or_root() {
        let mut root_details = HashMap::new();
        root_details.insert("uid".to_owned(), OwnedValue::from(0_u32));
        let root_ids = vec![("unix-user".to_owned(), root_details)];
        assert_eq!(extract_identity(&root_ids), "root");

        let mut other_details = HashMap::new();
        other_details.insert("uid".to_owned(), OwnedValue::from(424242_u32));
        let other_ids = vec![("unix-user".to_owned(), other_details)];
        assert_eq!(extract_identity(&other_ids), "424242");

        assert!(!extract_identity(&[]).is_empty());
    }
}

// endregion: --- Tests
