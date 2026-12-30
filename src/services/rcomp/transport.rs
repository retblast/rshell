//! One asynchronous worker owns the session socket and serializes requests.
use super::snapshot::{State, preserve_focus_history};
use crate::services::display_brightness::{Operation, Reading, rcomp_hdr};
use crate::services::hyprland::Snapshot;
use crate::services::rcomp_color::MonitorColorConfig;
use crate::services::rcomp_color::{ColorConfigStore, ColorIpcCommand, ColorTelemetry};
use crate::services::session::{Command, MAX_RETRIES, SessionUpdate};
use crate::{Error, Result};
use async_channel::{Receiver, Sender};
use async_io::{Async, Timer};
use futures_lite::{
    future,
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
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

async fn line(stream: &mut (impl AsyncBufRead + Unpin), bytes: &mut Vec<u8>) -> Result<()> {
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

async fn connect(
    path: &Path,
) -> Result<(Socket, String, Snapshot, BTreeMap<String, ColorTelemetry>)> {
    let mut stream = BufReader::new(Async::<UnixStream>::connect(path).await?);
    let mut bytes = Vec::new();
    line(&mut stream, &mut bytes).await?;
    let mut state: State = serde_json::from_slice(&bytes)?;
    let telemetry = state.take_colors();
    Ok((
        stream,
        state.generation.clone(),
        state.snapshot()?,
        telemetry,
    ))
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
            Ok((mut stream, generation, snapshot, telemetry)) => {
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
                    telemetry,
                    brightness: BTreeMap::new(),
                    store: None,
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

fn brightness_payload(connector: &str, brightness: f32) -> Result<Value> {
    if !brightness.is_finite() {
        return Err(Error::custom("Brightness must be finite"));
    }
    Ok(json!({"connector":connector,"brightness":brightness.clamp(0.05,1.0)}))
}

struct Peer<'a> {
    sequence: u64,
    session: u64,
    generation: String,
    snapshot: Snapshot,
    telemetry: BTreeMap<String, ColorTelemetry>,
    // Older snapshots omit brightness. Keep only acknowledged levels for live connectors.
    brightness: BTreeMap<String, u8>,
    store: Option<ColorConfigStore>,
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

    async fn publish_colors(
        &mut self,
        finished: bool,
        mut error: Option<crate::Failure>,
    ) -> Result<()> {
        if !self.telemetry.is_empty() && (self.store.is_none() || (finished && error.is_none())) {
            match ColorConfigStore::load().await {
                Ok(store) => self.store = Some(store),
                Err(reason) => {
                    self.store = None;
                    error = Some(reason.into());
                }
            }
        }
        let colors = self
            .store
            .iter()
            .flat_map(|store| {
                self.telemetry.iter().map(move |(name, telemetry)| {
                    (
                        name.clone(),
                        (store.config_for(name, telemetry), telemetry.clone()),
                    )
                })
            })
            .collect();
        self.send(SessionUpdate::OutputColors {
            session: self.session,
            colors,
            error,
            finished,
        })
        .await
    }

    async fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let mut state: State = serde_json::from_slice(bytes)?;
        if state.generation != self.generation {
            return Err(Error::custom("RComp generation changed"));
        }
        let telemetry = state.take_colors();
        let mut next = state.snapshot()?;
        if self.telemetry != telemetry {
            if !self.telemetry.keys().eq(telemetry.keys()) {
                self.store = None;
            }
            self.brightness.retain(|name, _| {
                telemetry
                    .get(name)
                    .is_some_and(|live| live.brightness.is_none())
            });
            self.telemetry = telemetry;
            self.publish_colors(false, None).await?;
        }
        preserve_focus_history(&self.snapshot, &mut next);
        if self.snapshot == next {
            return Ok(());
        }
        self.snapshot = next;
        self.publish().await
    }

    async fn listen(&mut self, stream: &mut Socket, requests: &Receiver<Command>) -> Result<()> {
        self.publish().await?;
        if !self.telemetry.is_empty() {
            self.publish_colors(false, None).await?;
        }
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
        stream: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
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
        stream.write_all(&request).await?;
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

    async fn adjust_brightness(
        &mut self,
        stream: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
        bytes: &mut Vec<u8>,
        connector: &str,
        operation: Operation,
        software: bool,
    ) -> Result<Result<Option<Reading>>> {
        let Some(live) = self.telemetry.get(connector) else {
            return Ok(Ok(None));
        };
        if live.mode.is_hdr() {
            if software || live.use_edid_defaults {
                return Ok(Err(Error::custom(
                    "HDR brightness unavailable during an output mode change or EDID comparison",
                )));
            }
            let Some(store) = &self.store else {
                return Ok(Err(Error::custom("Output color settings unavailable")));
            };
            let config = store.config_for(connector, live);
            let current = config.sdr_white_in_hdr_nits;
            let reading = rcomp_hdr(current, operation);
            if reading.percent != rcomp_hdr(current, Operation::Read).percent
                && let Some(nits) = reading.hdr_nits
            {
                let payload = MonitorColorConfig::set_sdr_white_payload(connector, nits as f32);
                if let Err(error) =
                    timed(self.request(stream, bytes, "set_color", serde_json::to_value(payload)?))
                        .await?
                {
                    return Ok(Err(error));
                }
                self.brightness.remove(connector);
                self.store = None;
                self.publish_colors(false, None).await?;
            }
            return Ok(Ok(Some(reading)));
        }
        if !software {
            return Ok(Ok(None));
        }
        let current = self.brightness.get(connector).copied().unwrap_or_else(|| {
            (live.brightness.unwrap_or(1.0).clamp(0.05, 1.0) * 100.0).round() as u8
        });
        let percent = operation.target(current).unwrap_or(current).max(5);
        if percent != current || matches!(operation, Operation::Set(_)) {
            let payload = brightness_payload(connector, f32::from(percent) / 100.0)?;
            if let Err(error) =
                timed(self.request(stream, bytes, "set_brightness", payload)).await?
            {
                return Ok(Err(error));
            }
            self.brightness.insert(connector.to_owned(), percent);
        }
        Ok(Ok(Some(Reading {
            percent,
            software: true,
            hdr_nits: None,
        })))
    }

    async fn handle(
        &mut self,
        command: Command,
        stream: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
        bytes: &mut Vec<u8>,
    ) -> Result<()> {
        let session = self.session;
        let (target, action, key, value) = match command {
            Command::Logout {
                session: target,
                done,
            } => {
                if target != session {
                    let _ = done.try_send(Err(Error::custom("RComp session changed").into()));
                    return Ok(());
                }
                let result = timed(self.request(stream, bytes, "logout", json!("confirm"))).await;
                match result {
                    Ok(reply) => {
                        let _ = done.try_send(reply.map_err(Into::into));
                        return Ok(());
                    }
                    Err(error) => {
                        let _ = done.try_send(Err((&error).into()));
                        return Err(error);
                    }
                }
            }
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
            Command::ToggleShrinkable {
                session,
                action,
                address,
            } => (session, Some(action), "toggle_shrinkable", json!(address)),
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
                    .filter(|client| client.workspace == Some(workspace.value() as i64))
                    .filter_map(|client| Some((client.focus_history_id?, &client.address)))
                    .min_by_key(|(rank, _)| *rank)
                    .map(|(_, address)| address.clone());
                return self
                    .send(SessionUpdate::WorkspaceFocus {
                        session,
                        workspace,
                        address,
                    })
                    .await;
            }
            Command::DropWindow {
                session: target,
                address,
                workspace,
            } if target == session => {
                let workspace = workspace
                    .value()
                    .checked_sub(1)
                    .ok_or("Invalid workspace")?;
                let payload = json!({"window":address,"workspace":workspace});
                if let Err(reason) =
                    timed(self.request(stream, bytes, "move_window", payload)).await?
                {
                    self.send(SessionUpdate::WorkspaceDropFailed {
                        session,
                        reason: reason.into(),
                    })
                    .await?;
                }
                return Ok(());
            }
            Command::FocusMonitor {
                session: target,
                monitor,
            } if target == session => {
                if let Err(reason) =
                    timed(self.request(stream, bytes, "focus_monitor", json!(monitor))).await?
                {
                    log::warn!("Could not focus output {monitor}: {reason}");
                }
                return Ok(());
            }
            Command::Brightness {
                session: target,
                connector,
                operation,
                software,
                done,
            } => {
                if target != session || done.is_closed() {
                    let _ = done.try_send(Err(Error::custom("RComp session changed")));
                    return Ok(());
                }
                let result = self
                    .adjust_brightness(stream, bytes, &connector, operation, software)
                    .await?;
                let _ = done.try_send(result);
                return Ok(());
            }
            Command::Color {
                session: target,
                command,
            } if target == session => {
                let (key, value, connector) = match command {
                    ColorIpcCommand::SetColor(payload) => {
                        if !self.telemetry.contains_key(&payload.connector) || self.store.is_none()
                        {
                            return self
                                .publish_colors(
                                    true,
                                    Some(Error::custom("Output color settings unavailable").into()),
                                )
                                .await;
                        }
                        (
                            "set_color",
                            serde_json::to_value(&payload)?,
                            Some(payload.connector),
                        )
                    }
                    ColorIpcCommand::ReloadColor => ("reload_color", Value::Null, None),
                };
                let result = timed(self.request(stream, bytes, key, value)).await?;
                let applied = result.is_ok();
                self.publish_colors(true, result.err().map(Into::into))
                    .await?;
                if applied {
                    // rcomp rebuilds the output state when applying a color configuration.
                    if let Some(name) = connector {
                        self.brightness.remove(&name);
                    } else if let Some(store) = &self.store {
                        self.brightness
                            .retain(|name, _| !store.monitors.contains_key(name));
                    }
                }
                return Ok(());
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
    use futures_lite::io::Cursor;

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
    fn test_services_rcomp_logout_confirms_and_reports_rejections() -> Result<()> {
        async_io::block_on(timed(async {
            // -- Setup & Fixtures
            let mut socket = Cursor::new(Vec::new());
            let (updates, events) = async_channel::bounded(1);
            let mut peer = peer(&updates)?;
            let mut bytes = Vec::new();

            // -- Exec & Check
            let (done, reply) = async_channel::bounded(1);
            peer.handle(
                Command::Logout { session: 6, done },
                &mut socket,
                &mut bytes,
            )
            .await?;
            assert!(matches!(reply.try_recv(), Ok(Err(_))));
            assert_eq!(peer.sequence, 0);
            assert!(socket.into_inner().is_empty());
            for (action, result) in [(1, "inactive"), (2, "applied")] {
                let (done, reply) = async_channel::bounded(1);
                let response =
                    json!({"version":1,"generation":"first","action":action,"result":result});
                // Buffer the reply first so writes append after it in the same cursor.
                let mut socket = BufReader::new(Cursor::new(format!("{response}\n").into_bytes()));
                let offset = socket.fill_buf().await?.len();
                peer.handle(
                    Command::Logout { session: 7, done },
                    &mut socket,
                    &mut bytes,
                )
                .await?;
                let data = socket.into_inner().into_inner();
                let request = &data[offset..];
                assert!(request.ends_with(b"\n"));
                assert_eq!(
                    serde_json::from_slice::<Value>(request)?,
                    json!({"version":1,"generation":"first","action":action,"logout":"confirm"})
                );
                let reply = reply.try_recv().map_err(Error::custom_from_err)?;
                assert_eq!(reply.is_ok(), result == "applied");
                if let Err(error) = reply {
                    assert!(error.to_string().contains("inactive"));
                }
                assert!(events.is_empty());
            }
            Ok(())
        }))
    }

    #[test]
    fn test_services_rcomp_toggle_shrinkable_reports_applied_and_unknown_window() -> Result<()> {
        async_io::block_on(timed(async {
            let (updates, events) = async_channel::bounded(4);
            let mut peer = peer(&updates)?;
            let mut bytes = Vec::new();
            for (action, result, ok) in [(1_u64, "applied", true), (2, "unknown_window", false)] {
                let response =
                    json!({"version":1,"generation":"first","action":action,"result":result});
                let mut socket = BufReader::new(Cursor::new(format!("{response}\n").into_bytes()));
                let offset = socket.fill_buf().await?.len();
                peer.handle(
                    Command::ToggleShrinkable {
                        session: 7,
                        action: ActionId::new(action),
                        address: "w".to_owned(),
                    },
                    &mut socket,
                    &mut bytes,
                )
                .await?;
                let data = socket.into_inner().into_inner();
                assert_eq!(
                    serde_json::from_slice::<Value>(&data[offset..])?,
                    json!({"version":1,"generation":"first","action":action,"toggle_shrinkable":"w"})
                );
                let SessionUpdate::CommandFinished { result, .. } =
                    events.try_recv().map_err(Error::custom_from_err)?
                else {
                    return Err("Expected CommandFinished".into());
                };
                assert_eq!(result.is_ok(), ok);
                if !ok {
                    assert!(
                        result
                            .err()
                            .ok_or("Expected rejection")?
                            .to_string()
                            .contains("unknown_window")
                    );
                }
            }
            Ok(())
        }))
    }

    #[test]
    fn test_services_rcomp_refresh_workspace_focus_uses_observed_order() -> Result<()> {
        async_io::block_on(timed(async {
            // -- Setup & Fixtures
            let mut socket = Cursor::new(Vec::new());
            let (updates, events) = async_channel::bounded(4);
            let mut peer = peer(&updates)?;
            let mut state: Value = serde_json::from_str(SNAPSHOT)?;
            let window = |id, workspace, focused| json!({"id":id,"app_id":"app","title":id,"workspace":workspace,"focused":focused});

            // -- Exec
            for focused in ["second", "other"] {
                state["windows"] = json!([
                    window("w", 0, false),
                    window("second", 0, focused == "second"),
                    window("other", 42, focused == "other")
                ]);
                peer.update(&serde_json::to_vec(&state)?).await?;
                assert!(matches!(
                    events.try_recv(),
                    Ok(SessionUpdate::Snapshot { .. })
                ));
            }
            let workspace = WorkspaceId::new(1);
            peer.handle(
                Command::RefreshWorkspaceFocus {
                    session: 7,
                    workspace,
                },
                &mut socket,
                &mut Vec::new(),
            )
            .await?;

            // -- Check
            assert!(
                matches!(events.try_recv(), Ok(SessionUpdate::WorkspaceFocus {
                address: Some(address), ..
            }) if address == "second")
            );
            Ok(())
        }))
    }

    #[test]
    fn test_services_rcomp_update_suppresses_duplicates_and_clears_absent_layout() -> Result<()> {
        async_io::block_on(timed(async {
            // -- Setup & Fixtures
            let (updates, events) = async_channel::bounded(4);
            let mut peer = peer(&updates)?;
            let mut state: Value = serde_json::from_str(SNAPSHOT)?;
            state
                .as_object_mut()
                .ok_or("Expected a snapshot object")?
                .remove("keyboard_layout");
            let missing = serde_json::to_vec(&state)?;

            // -- Exec
            peer.update(SNAPSHOT.as_bytes()).await?;
            peer.update(&missing).await?;
            peer.update(&missing).await?;

            // -- Check
            assert!(
                matches!(events.try_recv(), Ok(SessionUpdate::Snapshot { snapshot, .. })
                if snapshot.keyboard_layout.is_none())
            );
            assert!(events.is_empty());
            Ok(())
        }))
    }

    #[test]
    fn test_rcomp_request_rejects_stale_session_and_translates_workspace() -> Result<()> {
        async_io::block_on(timed(async {
            let (socket, server) = Async::<UnixStream>::pair()?;
            let mut socket = BufReader::new(socket);
            let mut server = BufReader::new(server);
            let (updates, events) = async_channel::bounded(4);
            let mut peer = peer(&updates)?;
            peer.snapshot = Snapshot::default();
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

    #[test]
    fn test_services_rcomp_move_window_and_focus_monitor() -> Result<()> {
        async_io::block_on(timed(async {
            // -- Setup & Fixtures
            let (updates, events) = async_channel::bounded(2);
            let mut peer = peer(&updates)?;
            let move_window = Command::DropWindow {
                session: 7,
                address: "w".into(),
                workspace: WorkspaceId::new(43),
            };
            let focus = Command::FocusMonitor {
                session: 7,
                monitor: "DP-2".into(),
            };

            // -- Exec & Check
            let request = exchange(&mut peer, move_window, "unknown_window").await?;
            assert_eq!(request["move_window"], json!({"window":"w","workspace":42}));
            assert!(matches!(
                events.try_recv(),
                Ok(SessionUpdate::WorkspaceDropFailed { session: 7, .. })
            ));
            let request = exchange(&mut peer, focus, "applied").await?;
            assert_eq!(request["focus_monitor"], "DP-2");
            assert!(events.is_empty());
            Ok(())
        }))
    }

    #[test]
    fn test_services_rcomp_color_requests_and_telemetry_only_update() -> Result<()> {
        async_io::block_on(timed(async {
            // -- Setup & Fixtures
            let (updates, events) = async_channel::bounded(4);
            let mut peer = peer(&updates)?;
            let mut state: Value = serde_json::from_str(SNAPSHOT)?;
            let color = json!({"mode":"sdr-native","effective_wire_bpc":"Bpc8","buffer_bpc":8,"dither_mode":"none","luminance_factor":1.0});
            peer.telemetry
                .insert("External".into(), serde_json::from_value(color.clone())?);
            peer.store = Some(ColorConfigStore::default());
            state["outputs"][0]["color"] = color;
            state["outputs"][0]["color"]["cache_hits"] = json!(5);
            let bytes = serde_json::to_vec(&state)?;

            // -- Exec & Check
            peer.update(&bytes).await?;
            peer.update(&bytes).await?;
            let Ok(SessionUpdate::OutputColors {
                colors,
                finished: false,
                ..
            }) = events.try_recv()
            else {
                return Err("Expected telemetry".into());
            };
            assert_eq!(colors["External"].1.cache_hits, 5);
            assert!(events.is_empty());
            let command = crate::services::night_light::rcomp_command("External", 4200);
            let request = exchange(
                &mut peer,
                Command::Color {
                    session: 7,
                    command,
                },
                "unavailable",
            )
            .await?;
            assert_eq!(
                request["set_color"],
                json!({"connector":"External","night_light_kelvin":4200})
            );
            assert!(matches!(
                events.try_recv(),
                Ok(SessionUpdate::OutputColors {
                    finished: true,
                    error: Some(_),
                    ..
                })
            ));
            peer.telemetry.clear();
            let request = exchange(
                &mut peer,
                Command::Color {
                    session: 7,
                    command: ColorIpcCommand::ReloadColor,
                },
                "applied",
            )
            .await?;
            assert_eq!(request.get("reload_color"), Some(&Value::Null));
            assert!(matches!(
                events.try_recv(),
                Ok(SessionUpdate::OutputColors {
                    finished: true,
                    error: None,
                    ..
                })
            ));
            Ok(())
        }))
    }

    #[test]
    fn test_services_rcomp_brightness_payload_clamps_and_rejects_nonfinite_values() -> Result<()> {
        // -- Exec & Check
        for (input, expected) in [(-1.0, 0.05_f32), (0.75, 0.75), (1.5, 1.0)] {
            let payload = brightness_payload("DP-1", input)?;
            assert_eq!(payload["connector"], "DP-1");
            assert_eq!(
                serde_json::from_value::<f32>(payload["brightness"].clone())?,
                expected
            );
        }
        for input in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(brightness_payload("DP-1", input).is_err());
        }
        Ok(())
    }

    #[test]
    fn test_services_rcomp_brightness_uses_confirmed_levels_and_hdr_white() -> Result<()> {
        async_io::block_on(timed(async {
            // -- Setup & Fixtures
            let (updates, _events) = async_channel::bounded(2);
            let mut peer = peer(&updates)?;
            let color = serde_json::from_value(
                json!({"mode":"sdr-native","effective_wire_bpc":"Bpc8","buffer_bpc":8,"dither_mode":"none","luminance_factor":1.0}),
            )?;
            peer.telemetry.insert("External".into(), color);
            peer.store = Some(ColorConfigStore::default());

            // -- Exec & Check
            for (result, expected) in [("applied", 75), ("unavailable", 50)] {
                let (done, reply) = async_channel::bounded(1);
                let command = Command::Brightness {
                    session: 7,
                    connector: "External".into(),
                    operation: Operation::Adjust(-25),
                    software: true,
                    done,
                };
                let request = exchange(&mut peer, command, result).await?;
                assert_eq!(
                    request["set_brightness"],
                    json!({"connector":"External","brightness":f64::from(expected)/100.0})
                );
                assert_eq!(
                    reply.try_recv().map_err(Error::custom_from_err)?.is_ok(),
                    result == "applied"
                );
                assert_eq!(peer.brightness.get("External"), Some(&75));
            }
            peer.telemetry
                .get_mut("External")
                .ok_or("Missing telemetry")?
                .mode = crate::services::rcomp_color::ColorMode::Bt2100Pq;
            let (done, reply) = async_channel::bounded(1);
            let command = Command::Brightness {
                session: 7,
                connector: "External".into(),
                operation: Operation::Set(100),
                software: false,
                done,
            };
            let request = exchange(&mut peer, command, "unavailable").await?;
            assert_eq!(
                request["set_color"],
                json!({"connector":"External","sdr_white_nits":500.0})
            );
            assert!(matches!(reply.try_recv(), Ok(Err(_))));
            Ok(())
        }))
    }

    // -- Test Support
    async fn exchange(peer: &mut Peer<'_>, command: Command, result: &str) -> Result<Value> {
        let response =
            json!({"version":1,"generation":"first","action":peer.sequence+1,"result":result});
        let mut socket = BufReader::new(Cursor::new(format!("{response}\n").into_bytes()));
        let offset = socket.fill_buf().await?.len();
        peer.handle(command, &mut socket, &mut Vec::new()).await?;
        Ok(serde_json::from_slice(
            &socket.into_inner().into_inner()[offset..],
        )?)
    }

    fn peer(updates: &Sender<SessionUpdate>) -> Result<Peer<'_>> {
        Ok(Peer {
            sequence: 0,
            session: 7,
            generation: "first".into(),
            telemetry: BTreeMap::new(),
            brightness: BTreeMap::new(),
            store: None,
            snapshot: serde_json::from_str::<State>(SNAPSHOT)?.snapshot()?,
            updates,
        })
    }
}
// endregion: --- Tests
