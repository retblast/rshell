//! Decode RComp v1 snapshots at the compositor boundary.
use crate::services::hyprland::{Client, KeyboardLayout, Monitor, Snapshot, Workspace};
use crate::{Error, Result};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct State {
    version: u8,
    pub generation: String,
    outputs: Vec<Output>,
    workspaces: Vec<Slot>,
    windows: Vec<Window>,
    keyboard_layout: Option<String>,
    keyboard_layouts: Vec<String>,
}

#[derive(Deserialize)]
struct Output {
    name: String,
    focused: bool,
    x: i64,
    y: i64,
    width: u32,
    height: u32,
    scale_120: u32,
    workspace: u64,
}

#[derive(Deserialize)]
struct Slot {
    id: u64,
    number: u32,
}

#[derive(Deserialize)]
struct Window {
    id: String,
    app_id: String,
    title: String,
    workspace: u64,
    focused: bool,
}

// RComp starts at zero. The shell reserves zero for an unknown workspace.
fn identity(raw: u64) -> Result<i64> {
    i64::try_from(raw)
        .ok()
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| Error::custom("RComp workspace ID is out of range"))
}

impl State {
    pub(super) fn snapshot(self) -> Result<Snapshot> {
        if self.version != 1 || self.generation.is_empty() {
            return Err(Error::custom("Invalid RComp session header"));
        }
        let mut snapshot = Snapshot::default();
        for slot in self.workspaces {
            snapshot.workspaces.push(Workspace {
                id: identity(slot.id)?,
                name: slot.number.to_string(),
                number: Some(slot.number),
            });
        }
        for (index, output) in self.outputs.into_iter().enumerate() {
            if output.scale_120 == 0 {
                return Err(Error::custom("Invalid RComp output scale"));
            }
            let scale = f64::from(output.scale_120) / 120.0;
            let pixels = |logical| (f64::from(logical) * scale).round() as i64;
            let workspace = identity(output.workspace)?;
            if output.focused {
                snapshot.active_workspace = Some(workspace);
            }
            snapshot.monitors.push(Monitor {
                id: index as i64,
                name: output.name,
                focused: output.focused,
                x: output.x,
                y: output.y,
                width: pixels(output.width),
                height: pixels(output.height),
                scale,
                active_workspace: Some(workspace),
                gaming_open: false,
            });
        }
        for window in self.windows {
            let workspace = Some(identity(window.workspace)?);
            if window.focused {
                snapshot.focused_window = Some(window.id.clone());
            }
            snapshot.clients.push(Client {
                address: window.id,
                class: window.app_id,
                title: window.title,
                workspace,
                monitor: snapshot
                    .monitors
                    .iter()
                    .find(|m| m.active_workspace == workspace)
                    .map(|m| m.id),
                focus_history_id: window.focused.then_some(0),
            });
        }
        snapshot.keyboard_layout = self.keyboard_layout.map(|layout| KeyboardLayout {
            name: "seat".into(),
            layout,
            configured_layouts: Some(self.keyboard_layouts.len()),
        });
        Ok(snapshot)
    }
}
