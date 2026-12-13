//! Default audio routes and microphone controls through WirePlumber.

use std::collections::HashMap;

use crate::services::volume::{VolumeBackend, VolumeReading, WpctlBackend, parse_reading};
use crate::{Error, Result};

const DEFAULT_INPUT: &str = "@DEFAULT_AUDIO_SOURCE@";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Output,
    Input,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub id: u32,
    pub name: String,
    pub selected: bool,
    node_name: String,
}

#[derive(Debug, Default)]
pub struct State {
    pub outputs: Vec<Endpoint>,
    pub inputs: Vec<Endpoint>,
    pub microphone: Option<VolumeReading>,
}

#[derive(Clone)]
pub enum Action {
    Select(Direction, Endpoint),
    MicrophoneMute(bool),
}

/// Apply a request and read the resulting state on the background worker.
pub fn run(action: Option<Action>) -> Result<State> {
    run_with(&WpctlBackend, action)
}

fn run_with(backend: &dyn VolumeBackend, action: Option<Action>) -> Result<State> {
    match &action {
        Some(Action::Select(direction, selected)) => {
            let state = read_endpoints(backend)?;
            if !endpoints(&state, *direction)
                .iter()
                .any(|item| item.id == selected.id && item.node_name == selected.node_name)
            {
                return Err(Error::custom("The audio device is no longer available"));
            }
            backend.run(&["set-default".to_owned(), selected.id.to_string()])?;
        }
        Some(Action::MicrophoneMute(muted)) => {
            backend.run(&[
                "set-mute".to_owned(),
                DEFAULT_INPUT.to_owned(),
                u8::from(*muted).to_string(),
            ])?;
        }
        None => {}
    }
    let mut state = read_endpoints(backend)?;
    state.microphone = read_microphone(backend).ok();
    let confirmed = match action {
        Some(Action::Select(direction, selected)) => {
            endpoints(&state, direction).iter().any(|item| {
                item.selected && item.id == selected.id && item.node_name == selected.node_name
            })
        }
        Some(Action::MicrophoneMute(muted)) => state
            .microphone
            .as_ref()
            .is_some_and(|reading| reading.muted == muted),
        None => true,
    };
    if !confirmed {
        return Err(Error::custom(
            "WirePlumber did not confirm the audio change",
        ));
    }
    if (!state.outputs.is_empty() || !state.inputs.is_empty())
        && let Ok(status) = backend.run(&["status".to_owned()])
    {
        set_display_names(&mut state, &status);
    }
    Ok(state)
}

/// A gain drag only needs to read back the input. Enumerating every route
/// and its display name on each pointer move delays the next write.
pub fn set_microphone_volume(percent: u8) -> Result<VolumeReading> {
    set_microphone_volume_with(&WpctlBackend, percent)
}

fn set_microphone_volume_with(backend: &dyn VolumeBackend, percent: u8) -> Result<VolumeReading> {
    let percent = percent.min(100);
    backend.run(&[
        "set-volume".to_owned(),
        DEFAULT_INPUT.to_owned(),
        format!("{percent}%"),
    ])?;
    let reading = read_microphone(backend)?;
    if reading.percentage() != percent {
        return Err(Error::custom(
            "WirePlumber did not confirm the microphone level",
        ));
    }
    Ok(reading)
}

fn read_microphone(backend: &dyn VolumeBackend) -> Result<VolumeReading> {
    let text = backend.run(&["get-volume".to_owned(), DEFAULT_INPUT.to_owned()])?;
    parse_reading(&text)
}

fn endpoints(state: &State, direction: Direction) -> &[Endpoint] {
    match direction {
        Direction::Output => &state.outputs,
        Direction::Input => &state.inputs,
    }
}

fn read_endpoints(backend: &dyn VolumeBackend) -> Result<State> {
    let output = backend.run(&["list".to_owned(), "audio".to_owned()])?;
    Ok(parse_endpoints(&output))
}

fn parse_endpoints(output: &str) -> State {
    let mut state = State::default();
    for line in output.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [id, name, media, selected, ..] = fields.as_slice() else {
            continue;
        };
        let Ok(id) = id.parse::<u32>() else {
            continue;
        };
        let list = match *media {
            "audio/sink" => &mut state.outputs,
            "audio/source" => &mut state.inputs,
            _ => continue,
        };
        if name.is_empty() {
            continue;
        }
        if let Some(existing) = list.iter_mut().find(|endpoint| endpoint.id == id) {
            existing.selected |= selected.trim() == "*";
        } else {
            list.push(Endpoint {
                id,
                name: (*name).to_owned(),
                selected: selected.trim() == "*",
                node_name: (*name).to_owned(),
            });
        }
    }
    state
}

fn set_display_names(state: &mut State, status: &str) {
    // The TSV list supplies IDs and selection. Status supplies friendly
    // descriptions. A missing description leaves the node name.
    let names: HashMap<u32, &str> = status
        .lines()
        .filter_map(|line| {
            let (prefix, name) = line.split_once(". ")?;
            let id = prefix.trim_start_matches([' ', '│', '*']).parse().ok()?;
            let name = name
                .split_once(" [vol:")
                .map_or(name, |(name, _)| name)
                .trim();
            (!name.is_empty()).then_some((id, name))
        })
        .collect();
    for item in state.outputs.iter_mut().chain(&mut state.inputs) {
        if let Some(name) = names.get(&item.id) {
            item.name = (*name).to_owned();
        }
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

    use super::*;

    #[test]
    fn test_services_audio_devices_run_with_select_confirms_the_new_route() -> Result<()> {
        // -- Setup & Fixtures
        let backend = Fixture::new(true);
        let headphones = backend.headphones()?;

        // -- Exec
        let state = run_with(
            &backend,
            Some(Action::Select(Direction::Output, headphones.clone())),
        )?;

        // -- Check
        assert_eq!(state.outputs.len(), 2);
        assert_eq!(state.outputs[0].name, "Laptop speakers");
        assert_eq!(
            state
                .outputs
                .iter()
                .find(|device| device.selected)
                .map(|device| device.id),
            Some(41)
        );
        assert_eq!(
            state.microphone.as_ref().map(VolumeReading::percentage),
            Some(63)
        );
        assert!(run_with(&backend, Some(Action::Select(Direction::Input, headphones))).is_err());

        Ok(())
    }

    #[test]
    fn test_services_audio_devices_run_with_select_reports_an_unconfirmed_change() -> Result<()> {
        // -- Setup & Fixtures
        let backend = Fixture::new(false);
        let headphones = backend.headphones()?;

        // -- Exec & Check
        assert!(
            run_with(
                &backend,
                Some(Action::Select(Direction::Output, headphones))
            )
            .is_err()
        );
        assert_eq!(backend.selected.load(Ordering::Relaxed), 40);

        Ok(())
    }

    #[test]
    fn test_services_audio_devices_run_with_select_rejects_a_reused_node_id() -> Result<()> {
        // -- Setup & Fixtures
        let backend = Fixture::new(true);
        let mut stale = backend.headphones()?;
        stale.node_name = "Old headset".to_owned();

        // -- Exec & Check
        assert!(run_with(&backend, Some(Action::Select(Direction::Output, stale))).is_err());
        assert_eq!(backend.selected.load(Ordering::Relaxed), 40);
        Ok(())
    }

    #[test]
    fn test_services_audio_devices_run_with_confirms_microphone_gain_and_mute() -> Result<()> {
        // -- Setup & Fixtures
        let backend = Fixture::new(true);

        // -- Exec
        let microphone = set_microphone_volume_with(&backend, 35)?;
        let unmuted = run_with(&backend, Some(Action::MicrophoneMute(false)))?;

        // -- Check
        assert_eq!(microphone.percentage(), 35);
        assert!(microphone.muted);
        let microphone = unmuted.microphone.ok_or("Should report microphone mute")?;
        assert_eq!(microphone.percentage(), 35);
        assert!(!microphone.muted);
        assert_eq!(backend.selected.load(Ordering::Relaxed), 40);
        Ok(())
    }

    #[test]
    fn test_services_audio_devices_set_microphone_volume_with_checks_readback() -> Result<()> {
        // -- Setup & Fixtures
        let backend = Fixture::new(true);
        let unchanged = Fixture::new(false);

        // -- Exec & Check
        assert_eq!(set_microphone_volume_with(&backend, 150)?.percentage(), 100);
        assert_eq!(set_microphone_volume_with(&backend, 0)?.percentage(), 0);
        assert!(set_microphone_volume_with(&unchanged, 12).is_err());
        assert_eq!(unchanged.microphone_gain.load(Ordering::Relaxed), 63);
        Ok(())
    }

    struct Fixture {
        selected: AtomicU32,
        microphone_gain: AtomicU8,
        microphone_mute: AtomicBool,
        accept_changes: bool,
    }

    impl Fixture {
        fn new(accept_changes: bool) -> Self {
            Self {
                selected: AtomicU32::new(40),
                microphone_gain: AtomicU8::new(63),
                microphone_mute: AtomicBool::new(true),
                accept_changes,
            }
        }

        fn headphones(&self) -> Result<Endpoint> {
            read_endpoints(self)?
                .outputs
                .into_iter()
                .find(|item| item.id == 41)
                .ok_or_else(|| "Should list headphones".into())
        }
    }

    impl VolumeBackend for Fixture {
        fn run(&self, args: &[String]) -> Result<String> {
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            match args.as_slice() {
                ["list", "audio"] => {
                    let selected = self.selected.load(Ordering::Relaxed);
                    let speaker = if selected == 40 { "*" } else { " " };
                    let headphones = if selected == 41 { "*" } else { " " };
                    Ok(format!(
                        "40\tSpeaker\taudio/sink\t{speaker}\n41\tHeadphones\taudio/sink\t{headphones}\tstereo\n42\tMic\taudio/source\t*\n"
                    ))
                }
                ["get-volume", DEFAULT_INPUT] => {
                    let level = f64::from(self.microphone_gain.load(Ordering::Relaxed)) / 100.;
                    let mute = if self.microphone_mute.load(Ordering::Relaxed) {
                        " [MUTED]"
                    } else {
                        ""
                    };
                    Ok(format!("Volume: {level:.2}{mute}"))
                }
                ["set-volume", DEFAULT_INPUT, level] => {
                    let level = level
                        .trim_end_matches('%')
                        .parse()
                        .map_err(Error::custom_from_err)?;
                    if self.accept_changes {
                        self.microphone_gain.store(level, Ordering::Relaxed);
                    }
                    Ok(String::new())
                }
                ["set-mute", DEFAULT_INPUT, muted] => {
                    self.microphone_mute.store(*muted == "1", Ordering::Relaxed);
                    Ok(String::new())
                }
                ["status"] => {
                    Ok("Audio\n ├─ Sinks:\n │      40. Laptop speakers [vol: 0.63]\n".to_owned())
                }
                ["set-default", id] => {
                    if self.accept_changes {
                        self.selected.store(
                            id.parse().map_err(Error::custom_from_err)?,
                            Ordering::Relaxed,
                        );
                    }
                    Ok(String::new())
                }
                _ => Err(Error::custom(format!("Unexpected arguments {args:?}"))),
            }
        }
    }
}

// endregion: --- Tests
