//! Decode RComp v1 snapshots at the compositor boundary.
use crate::services::hyprland::{
    Client, KeyboardLayout, LayerSurface, Monitor, Snapshot, WindowRect, Workspace,
};
use crate::services::rcomp_color::ColorTelemetry;
use crate::{Error, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};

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

#[derive(Deserialize, Default)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Deserialize)]
struct LayerGeometry {
    namespace: String,
    #[serde(default)]
    layer: String,
    #[serde(default)]
    rect: Option<Rect>,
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

    #[serde(default)]
    underlying_workspace: Option<u64>,

    #[serde(default)]
    layers: Vec<LayerGeometry>,

    #[serde(default)]
    color: Option<ColorTelemetry>,
}

#[derive(Deserialize)]
struct Slot {
    id: u64,
    number: u32,

    #[serde(default)]
    floating: bool,
}

#[derive(Deserialize)]
struct Window {
    id: String,
    app_id: String,
    title: String,
    workspace: u64,
    focused: bool,

    #[serde(default)]
    output: Option<String>,

    #[serde(default)]
    rect: Option<Rect>,

    #[serde(default)]
    shrinkable: bool,

    #[serde(default)]
    shrunk: bool,
}

// RComp starts at zero. The shell reserves zero for an unknown workspace.
fn identity(raw: u64) -> Result<i64> {
    i64::try_from(raw)
        .ok()
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| Error::custom("RComp workspace ID is out of range"))
}

impl State {
    pub(super) fn take_colors(&mut self) -> BTreeMap<String, ColorTelemetry> {
        self.outputs
            .iter_mut()
            .filter_map(|output| Some((output.name.clone(), output.color.take()?)))
            .collect()
    }

    pub(super) fn snapshot(self) -> Result<Snapshot> {
        if self.version != 1 || self.generation.is_empty() {
            return Err(Error::custom("Invalid RComp session header"));
        }
        let mut snapshot = Snapshot::default();
        for slot in &self.workspaces {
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
                snapshot.active_workspace_floating = self
                    .workspaces
                    .iter()
                    .find(|slot| slot.id == output.workspace)
                    .is_some_and(|slot| slot.floating);
            }
            snapshot.monitors.push(Monitor {
                id: index as i64,
                name: output.name.clone(),
                focused: output.focused,
                x: output.x,
                y: output.y,
                width: pixels(output.width),
                height: pixels(output.height),
                scale,
                active_workspace: Some(workspace),
                gaming_open: false,
                underlying_workspace: output.underlying_workspace.map(identity).transpose()?,
            });
            if !output.layers.is_empty() {
                snapshot.layer_surfaces.push((
                    output.name.clone(),
                    output
                        .layers
                        .into_iter()
                        .map(|layer| LayerSurface {
                            namespace: layer.namespace,
                            layer: layer.layer,
                            rect: layer.rect.map(|rect| WindowRect {
                                x: rect.x,
                                y: rect.y,
                                w: rect.w,
                                h: rect.h,
                            }),
                        })
                        .collect(),
                ));
            }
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
                    .find(|monitor| match window.output.as_deref() {
                        Some(name) => monitor.name == name,
                        None => monitor.active_workspace == workspace,
                    })
                    .map(|m| m.id),
                focus_history_id: window.focused.then_some(0),
                shrinkable: window.shrinkable,
                shrunk: window.shrunk,
                rect: window.rect.map(|rect| WindowRect {
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                }),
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

/// RComp reports only current focus. Keep observed clients in recency order
/// within this connection and drop closed windows.
pub(super) fn preserve_focus_history(previous: &Snapshot, next: &mut Snapshot) {
    let previous_ranks: HashMap<_, _> = previous
        .clients
        .iter()
        .filter_map(|client| Some((client.address.as_str(), client.focus_history_id?)))
        .collect();
    let mut ranked: Vec<_> = next
        .clients
        .iter_mut()
        .filter_map(|client| {
            let rank = if next.focused_window.as_ref() == Some(&client.address) {
                0
            } else {
                previous_ranks
                    .get(client.address.as_str())?
                    .saturating_add(1)
            };
            Some((rank, client))
        })
        .collect();
    ranked.sort_unstable_by_key(|(rank, _)| *rank);
    for (rank, (_, client)) in (0..).zip(ranked) {
        client.focus_history_id = Some(rank);
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn test_services_rcomp_snapshot_floating_defaults_to_false() -> Result<()> {
        // -- Setup & Fixtures
        let workspaces = json!([{"id": 0, "number": 1}]);
        let outputs = vec![output("DP-1", true, 0)];

        // -- Exec
        let snapshot = snapshot(workspaces, outputs, vec![])?;

        // -- Check
        assert_eq!(snapshot.active_workspace, Some(1));
        assert!(!snapshot.active_workspace_floating);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_floating_follows_focused_output() -> Result<()> {
        // -- Setup & Fixtures
        let workspaces = json!([
            {"id": 0, "number": 1, "floating": false},
            {"id": 1, "number": 2, "floating": true}
        ]);

        for focused_workspace in [0, 1] {
            let outputs = vec![
                output("DP-1", focused_workspace == 0, 0),
                output("DP-2", focused_workspace == 1, 1),
            ];

            // -- Exec
            let snapshot = snapshot(workspaces.clone(), outputs, vec![])?;

            // -- Check
            assert_eq!(
                snapshot.active_workspace,
                Some(identity(focused_workspace)?)
            );
            assert_eq!(snapshot.active_workspace_floating, focused_workspace == 1);
        }
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_uses_explicit_output_for_inactive_workspace() -> Result<()> {
        // -- Setup & Fixtures
        let outputs = vec![output("DP-1", true, 0), output("DP-2", false, 1)];
        let workspaces = json!([
            {"id": 0, "number": 1},
            {"id": 1, "number": 2},
            {"id": 2, "number": 3}
        ]);
        let windows = vec![
            json!({
                "id": "inactive", "focused": false, "workspace": 2, "output": "DP-2",
                "app_id": "test", "title": "inactive"
            }),
            json!({
                "id": "legacy", "focused": false, "workspace": 0,
                "app_id": "test", "title": "legacy"
            }),
            json!({
                "id": "disconnected", "focused": false, "workspace": 0, "output": "DP-3",
                "app_id": "test", "title": "disconnected"
            }),
        ];

        // -- Exec
        let snapshot = snapshot(workspaces, outputs, windows)?;

        // -- Check
        assert_eq!(snapshot.clients[0].monitor, Some(1));
        assert_eq!(snapshot.clients[1].monitor, Some(0));
        assert_eq!(snapshot.clients[2].monitor, None);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_shrinkable_and_shrunk_present() -> Result<()> {
        let snapshot = snapshot(
            json!([{"id": 0, "number": 1}]),
            vec![output("DP-1", true, 0)],
            vec![
                json!({"id": "w1", "focused": true, "workspace": 0, "app_id": "test", "title": "w1", "shrinkable": true, "shrunk": true}),
            ],
        )?;
        assert!(snapshot.clients[0].shrinkable);
        assert!(snapshot.clients[0].shrunk);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_shrinkable_and_shrunk_absent_default_false() -> Result<()> {
        let snapshot = snapshot(
            json!([{"id": 0, "number": 1}]),
            vec![output("DP-1", true, 0)],
            vec![
                json!({"id": "w1", "focused": true, "workspace": 0, "app_id": "test", "title": "w1"}),
            ],
        )?;
        assert!(!snapshot.clients[0].shrinkable);
        assert!(!snapshot.clients[0].shrunk);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_take_colors_keys_by_connector() -> Result<()> {
        // -- Setup & Fixtures
        let mut color_output = output("DP-2", false, 0);
        color_output["color"] = json!({
            "mode": "bt2100-pq",
            "effective_wire_bpc": "Bpc10",
            "buffer_bpc": 16,
            "dither_mode": "shader-blue-noise",
            "luminance_factor": 0.0203
        });
        let mut brightness_output = output("DP-3", false, 0);
        brightness_output["color"] = color_output["color"].clone();
        brightness_output["color"]["brightness"] = json!(0.75);
        let mut state = state(
            json!([{"id": 0, "number": 1}]),
            vec![output("DP-1", true, 0), color_output, brightness_output],
            vec![],
        )?;

        // -- Exec
        let colors = state.take_colors();

        // -- Check
        assert_eq!(colors.len(), 2);
        let color = colors.get("DP-2").ok_or("Should have DP-2 telemetry")?;
        assert_eq!(
            color.mode,
            crate::services::rcomp_color::ColorMode::Bt2100Pq
        );
        assert_eq!(color.brightness, None);
        let color = colors.get("DP-3").ok_or("Should have DP-3 telemetry")?;
        assert_eq!(color.brightness, Some(0.75));
        assert!(state.take_colors().is_empty());
        assert_eq!(state.snapshot()?.monitors.len(), 3);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_preserve_focus_history_promotes_focus() -> Result<()> {
        // -- Setup & Fixtures
        let mut previous =
            focus_snapshot(&[("closed", true), ("second", false), ("third", false)])?;
        previous.clients[1].focus_history_id = Some(1);
        previous.clients[2].focus_history_id = Some(2);
        let mut next = focus_snapshot(&[
            ("third", false),
            ("fresh", true),
            ("unseen", false),
            ("second", false),
        ])?;

        // -- Exec
        preserve_focus_history(&previous, &mut next);

        // -- Check
        assert_eq!(ranks(&next), [Some(2), Some(0), None, Some(1)]);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_preserve_focus_history_keeps_ranks_without_focus() -> Result<()>
    {
        // -- Setup & Fixtures
        let mut previous = focus_snapshot(&[("first", true), ("second", false)])?;
        previous.clients[1].focus_history_id = Some(1);
        let mut next = focus_snapshot(&[("second", false), ("first", false), ("unseen", false)])?;

        // -- Exec
        preserve_focus_history(&previous, &mut next);

        // -- Check
        assert_eq!(ranks(&next), [Some(1), Some(0), None]);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_optional_geometry_fields_present() -> Result<()> {
        let mut out = output("DP-1", true, 5);
        out["underlying_workspace"] = json!(2);
        out["layers"] = json!([
            {"namespace": "rshell.bar", "layer": "top", "rect": {"x": 0, "y": 0, "w": 1920, "h": 32}},
            {"namespace": "rshell.wallpaper", "layer": "background"}
        ]);
        let windows = vec![
            json!({"id": "w1", "focused": true, "workspace": 5, "app_id": "test", "title": "w1", "rect": {"x": 10, "y": 20, "w": 640, "h": 480}} ),
        ];
        let snapshot = snapshot(
            json!([{"id": 2, "number": 3}, {"id": 5, "number": 6}]),
            vec![out],
            windows,
        )?;
        assert_eq!(snapshot.monitors[0].active_workspace, Some(6));
        assert_eq!(snapshot.monitors[0].underlying_workspace, Some(3));
        assert_eq!(snapshot.layer_surfaces.len(), 1);
        assert_eq!(snapshot.layer_surfaces[0].0, "DP-1");
        assert_eq!(snapshot.layer_surfaces[0].1.len(), 2);
        assert_eq!(snapshot.layer_surfaces[0].1[0].namespace, "rshell.bar");
        assert_eq!(
            snapshot.layer_surfaces[0].1[0].rect,
            Some(WindowRect {
                x: 0,
                y: 0,
                w: 1920,
                h: 32
            })
        );
        assert_eq!(snapshot.layer_surfaces[0].1[1].rect, None);
        assert_eq!(
            snapshot.clients[0].rect,
            Some(WindowRect {
                x: 10,
                y: 20,
                w: 640,
                h: 480
            })
        );
        Ok(())
    }

    #[test]
    fn test_services_rcomp_snapshot_optional_geometry_fields_absent() -> Result<()> {
        let snapshot = snapshot(
            json!([{"id": 0, "number": 1}]),
            vec![output("DP-1", true, 0)],
            vec![
                json!({"id": "w1", "focused": true, "workspace": 0, "app_id": "test", "title": "w1"}),
            ],
        )?;
        assert_eq!(snapshot.monitors[0].underlying_workspace, None);
        assert!(snapshot.layer_surfaces.is_empty());
        assert_eq!(snapshot.clients[0].rect, None);
        Ok(())
    }

    // -- Test Support
    fn output(name: &str, focused: bool, workspace: u64) -> Value {
        json!({
            "name": name, "focused": focused, "workspace": workspace,
            "x": 0, "y": 0, "width": 1920, "height": 1080, "scale_120": 120
        })
    }

    fn snapshot(workspaces: Value, outputs: Vec<Value>, windows: Vec<Value>) -> Result<Snapshot> {
        state(workspaces, outputs, windows)?.snapshot()
    }

    fn state(workspaces: Value, outputs: Vec<Value>, windows: Vec<Value>) -> Result<State> {
        Ok(serde_json::from_value(json!({
            "version": 1,
            "generation": "test",
            "workspaces": workspaces,
            "outputs": outputs,
            "windows": windows,
            "keyboard_layouts": []
        }))?)
    }

    fn focus_snapshot(windows: &[(&str, bool)]) -> Result<Snapshot> {
        let windows = windows
            .iter()
            .map(|(id, focused)| {
                json!({
                    "id": id, "focused": focused, "workspace": 0,
                    "app_id": "test", "title": id
                })
            })
            .collect();
        snapshot(
            json!([{"id": 0, "number": 1}]),
            vec![output("DP-1", true, 0)],
            windows,
        )
    }

    fn ranks(snapshot: &Snapshot) -> Vec<Option<u32>> {
        snapshot
            .clients
            .iter()
            .map(|client| client.focus_history_id)
            .collect()
    }
}

// endregion: --- Tests
