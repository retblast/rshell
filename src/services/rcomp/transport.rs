//! One asynchronous worker owns the session socket and serializes requests.
use super::snapshot::State;
use crate::services::hyprland::Snapshot;
use crate::services::session::{Command, MAX_RETRIES, SessionUpdate};
use crate::{Error, Result};
use async_channel::{Receiver, Sender};
use async_io::{Async, Timer};
use futures_lite::{
    future,
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

type Socket = BufReader<Async<UnixStream>>;
const MAX_LINE: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
struct Reply {
    version: u8,
    generation: String,
    action: u64,
    result: String,
}

async fn line(stream: &mut Socket, bytes: &mut Vec<u8>) -> Result<()> {
    let remaining = MAX_LINE.saturating_sub(bytes.len());
    stream
        .take(remaining as u64)
        .read_until(b'\n', bytes)
        .await?;
    if bytes.last() != Some(&b'\n') {
        return Err(Error::custom("Incomplete or oversized RComp message"));
    }
    Ok(())
}

async fn timed<T>(operation: impl Future<Output = Result<T>>) -> Result<T> {
    future::race(operation, async {
        Timer::after(Duration::from_secs(3)).await;
        Err(Error::custom("RComp request timed out"))
    })
    .await
}

async fn connect(path: &Path) -> Result<(Socket, String, Snapshot)> {
    let mut stream = BufReader::new(Async::<UnixStream>::connect(path).await?);
    let mut bytes = Vec::new();
    line(&mut stream, &mut bytes).await?;
    let state: State = serde_json::from_slice(&bytes)?;
    Ok((stream, state.generation.clone(), state.snapshot()?))
}

pub(in crate::services) async fn run(
    path: PathBuf,
    requests: Receiver<Command>,
    updates: Sender<SessionUpdate>,
) {
    let mut session = 0;
    let mut attempt = 0_u32;
    while !requests.is_closed() {
        let result = match timed(connect(&path)).await {
            Ok((mut stream, generation, snapshot)) => {
                session += 1;
                attempt = 0;
                if updates
                    .send(SessionUpdate::Connected { session })
                    .await
                    .is_err()
                {
                    return;
                }
                let mut peer = Peer {
                    sequence: 0,
                    session,
                    generation,
                    snapshot,
                    updates: &updates,
                };
                peer.listen(&mut stream, &requests).await
            }
            Err(error) => Err(error),
        };
        let Err(error) = result else {
            return;
        };
        if updates
            .send(SessionUpdate::Disconnected {
                session,
                reason: error.into(),
                retrying: attempt < MAX_RETRIES,
            })
            .await
            .is_err()
        {
            return;
        }
        Timer::after(Duration::from_millis(100 << attempt.min(4))).await;
        attempt = attempt.saturating_add(1);
    }
}

struct Peer<'a> {
    sequence: u64,
    session: u64,
    generation: String,
    snapshot: Snapshot,
    updates: &'a Sender<SessionUpdate>,
}

impl Peer<'_> {
    async fn send(&self, update: SessionUpdate) -> Result<()> {
        self.updates
            .send(update)
            .await
            .map_err(|_| Error::custom("Session closed"))
    }

    async fn publish(&self) -> Result<()> {
        self.send(SessionUpdate::Snapshot {
            session: self.session,
            snapshot: self.snapshot.clone(),
        })
        .await
    }

    async fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let state: State = serde_json::from_slice(bytes)?;
        if state.generation != self.generation {
            return Err(Error::custom("RComp generation changed"));
        }
        self.snapshot = state.snapshot()?;
        self.publish().await
    }

    async fn listen(&mut self, stream: &mut Socket, requests: &Receiver<Command>) -> Result<()> {
        self.publish().await?;
        let mut bytes = Vec::new();
        loop {
            // Keep partial input when a command wins the race.
            let command = future::race(
                async {
                    line(stream, &mut bytes).await?;
                    Ok(None)
                },
                async { Ok::<_, Error>(Some(requests.recv().await)) },
            )
            .await?;
            match command {
                None => {
                    self.update(&bytes).await?;
                    bytes.clear();
                }
                Some(Err(_)) => return Ok(()),
                Some(Ok(command)) => self.handle(command, stream, &mut bytes).await?,
            }
        }
    }

    async fn request(
        &mut self,
        stream: &mut Socket,
        bytes: &mut Vec<u8>,
        key: &str,
        value: Value,
    ) -> Result<Result<()>> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("RComp request ID exhausted")?;
        let mut request = serde_json::to_vec(
            &json!({"version":1,"generation":self.generation,"action":self.sequence,(key):value}),
        )?;
        if request.len() > 1024 {
            return Ok(Err(Error::custom("RComp request too long")));
        }
        request.push(b'\n');
        stream.get_mut().write_all(&request).await?;
        loop {
            line(stream, bytes).await?;
            if let Ok(reply) = serde_json::from_slice::<Reply>(bytes) {
                bytes.clear();
                if reply.generation != self.generation
                    || reply.version != 1
                    || reply.action != self.sequence
                {
                    return Err(Error::custom("Unexpected RComp reply"));
                }
                return Ok(if reply.result == "applied" {
                    Ok(())
                } else {
                    Err(Error::custom(format!(
                        "RComp rejected {key}: {}",
                        reply.result
                    )))
                });
            }
            self.update(bytes).await?;
            bytes.clear();
        }
    }

    async fn handle(
        &mut self,
        command: Command,
        stream: &mut Socket,
        bytes: &mut Vec<u8>,
    ) -> Result<()> {
        let session = self.session;
        let (target, action, key, value) = match command {
            Command::FocusWorkspace {
                session,
                action,
                workspace,
            } => (
                session,
                Some(action),
                "focus_workspace",
                json!(
                    workspace
                        .value()
                        .checked_sub(1)
                        .ok_or("Invalid workspace")?
                ),
            ),
            Command::ActivateWindow {
                session,
                action,
                address,
                ..
            } => (session, Some(action), "focus_window", json!(address)),
            Command::SwitchKeyboardLayout { session } => {
                (session, None, "keyboard_layout", json!("next"))
            }
            Command::RefreshMonitors { session: target } if target == session => {
                return self
                    .send(SessionUpdate::MonitorSnapshot {
                        session,
                        monitors: Ok(self.snapshot.monitors.clone()),
                    })
                    .await;
            }
            Command::RefreshWorkspaceFocus {
                session: target,
                workspace,
            } if target == session => {
                let address = self
                    .snapshot
                    .clients
                    .iter()
                    .find(|client| client.workspace == Some(workspace.value() as i64))
                    .map(|c| c.address.clone());
                return self
                    .send(SessionUpdate::WorkspaceFocus {
                        session,
                        workspace,
                        address,
                    })
                    .await;
            }
            Command::DropWindow {
                session: target, ..
            } if target == session => {
                return self
                    .send(SessionUpdate::WorkspaceDropFailed {
                        session,
                        reason: Error::custom("RComp does not support moving a window by IPC")
                            .into(),
                    })
                    .await;
            }
            _ => return Ok(()),
        };
        if target != session {
            return Ok(());
        }
        let result = timed(self.request(stream, bytes, key, value)).await?;
        if let Some(action) = action {
            self.send(SessionUpdate::CommandFinished {
                session,
                action,
                result: result.map_err(Into::into),
            })
            .await
        } else {
            if result.is_ok() {
                timed(async {
                    line(stream, bytes).await?;
                    self.update(bytes).await?;
                    bytes.clear();
                    Ok(())
                })
                .await?;
            }
            let result = result.and_then(|_| {
                self.snapshot
                    .keyboard_layout
                    .clone()
                    .ok_or_else(|| Error::custom("No active keyboard"))
            });
            self.send(SessionUpdate::KeyboardLayoutChanged {
                session,
                result: result.map_err(Into::into),
            })
            .await
        }
    }
}

// region:    --- Tests
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ActionId, WorkspaceId};

    const SNAPSHOT: &str = r#"{"version":1,"generation":"first","outputs":[{"name":"External","focused":true,"x":0,"y":0,"width":768,"height":480,"scale_120":200,"workspace":0}],"workspaces":[{"id":0,"number":1},{"id":42,"number":2}],"windows":[{"id":"w","app_id":"org.example","title":"Editor","workspace":0,"focused":true}],"keyboard_layout":"es","keyboard_layouts":["es","us"]}"#;

    #[test]
    fn test_rcomp_snapshot_fractional_scale_and_stable_identity() -> Result<()> {
        let snapshot = serde_json::from_str::<State>(SNAPSHOT)?.snapshot()?;
        assert_eq!(snapshot.active_workspace, Some(1));
        assert_eq!(snapshot.workspaces[1].id, 43);
        assert_eq!(snapshot.workspaces[1].number, Some(2));
        assert_eq!(snapshot.monitors[0].width, 1280);
        assert_eq!(snapshot.monitors[0].height, 800);
        assert_eq!(snapshot.clients[0].monitor, Some(0));
        assert_eq!(snapshot.focused_window.as_deref(), Some("w"));
        Ok(())
    }

    #[test]
    fn test_rcomp_request_rejects_stale_session_and_translates_workspace() -> Result<()> {
        async_io::block_on(timed(async {
            let (socket, server) = Async::<UnixStream>::pair()?;
            let mut socket = BufReader::new(socket);
            let mut server = BufReader::new(server);
            let (updates, events) = async_channel::bounded(4);
            let mut peer = Peer {
                sequence: 0,
                session: 7,
                generation: "first".into(),
                snapshot: Snapshot::default(),
                updates: &updates,
            };
            let mut bytes = Vec::new();
            let command = |session| Command::FocusWorkspace {
                session,
                action: ActionId::new(4),
                workspace: WorkspaceId::new(1),
            };
            peer.handle(command(6), &mut socket, &mut bytes).await?;
            assert!(events.is_empty());
            server.get_mut().write_all(format!("{SNAPSHOT}\n{{\"version\":1,\"generation\":\"first\",\"action\":1,\"result\":\"applied\"}}\n").as_bytes()).await?;
            peer.handle(command(7), &mut socket, &mut bytes).await?;
            line(&mut server, &mut bytes).await?;
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes)?,
                json!({"version":1,"generation":"first","action":1,"focus_workspace":0})
            );
            assert!(matches!(
                events.try_recv(),
                Ok(SessionUpdate::Snapshot { session: 7, .. })
            ));
            assert!(
                matches!(events.try_recv(),Ok(SessionUpdate::CommandFinished {session:7,action,result:Ok(())}) if action == ActionId::new(4))
            );
            Ok(())
        }))
    }
}
// endregion: --- Tests
