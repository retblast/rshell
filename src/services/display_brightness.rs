//! Match display brightness controls to DRM connectors.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use super::backlight::{self, BacklightBackend, BacklightDevice};
use super::display_socket::DisplaySocket;
use super::hyprland::{self, SocketPaths};
use super::rcomp_color::{SDR_WHITE_MAX_NITS, SDR_WHITE_MIN_NITS};
use super::session::RcompBrightness;
use super::software_brightness::SoftwareBrightness;

// A bus-specific ddcutil command can take several seconds to initialize the display.
const DDC_TIMEOUT: Duration = Duration::from_secs(15);
const HDR_MIN_NITS: u32 = 40;
const HDR_MAX_NITS: u32 = 240;
const HDR_STEP_NITS: u32 = (HDR_MAX_NITS - HDR_MIN_NITS) / 100;
const HDR_RECHECK: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reading {
    pub percent: u8,
    pub software: bool,
    pub hdr_nits: Option<u32>,
}

enum Target {
    Native(BacklightDevice),
    Ddc(u32),
    Software,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::services) enum Operation {
    Read,
    Adjust(i8),
    Set(u8),
}

impl Operation {
    pub(in crate::services) fn target(self, current: u8) -> Option<u8> {
        match self {
            Self::Read => None,
            Self::Adjust(delta) => {
                Some((i16::from(current) + i16::from(delta)).clamp(0, 100) as u8)
            }
            Self::Set(percent) => Some(percent.min(100)),
        }
    }
}

pub(super) struct DisplayBrightness {
    use_ddc: bool,
    failed_ddc: BTreeMap<String, u32>,
    compositor: Option<SocketPaths>,
    rcomp: Option<RcompBrightness>,

    /// The display that software brightness connects to. A shell without a
    /// display has none.
    display: Option<DisplaySocket>,
    software: Option<SoftwareBrightness>,
}

impl DisplayBrightness {
    /// Brightness controls for the outputs of `display`. `RSHELL_DDC_BRIGHTNESS`
    /// set to `1` turns DDC on.
    pub(super) fn new(display: Option<DisplaySocket>, compositor: Option<SocketPaths>) -> Self {
        Self {
            use_ddc: std::env::var("RSHELL_DDC_BRIGHTNESS").as_deref() == Ok("1"),
            failed_ddc: BTreeMap::new(),
            compositor,
            rcomp: None,
            display,
            software: None,
        }
    }

    pub(super) fn set_rcomp(&mut self, client: RcompBrightness) {
        self.rcomp = Some(client);
    }

    pub(super) fn read(
        &mut self,
        output: &str,
        backend: &dyn BacklightBackend,
    ) -> crate::Result<Reading> {
        self.operate(output, backend, Operation::Read)
    }

    pub(super) fn adjust(
        &mut self,
        output: &str,
        backend: &dyn BacklightBackend,
        delta: i8,
    ) -> crate::Result<Reading> {
        self.operate(output, backend, Operation::Adjust(delta))
    }

    pub(super) fn set(
        &mut self,
        output: &str,
        backend: &dyn BacklightBackend,
        percent: u8,
    ) -> crate::Result<Reading> {
        self.operate(output, backend, Operation::Set(percent))
    }

    pub(super) fn retain_outputs(&mut self, names: &[String]) {
        self.failed_ddc.retain(|name, _| names.contains(name));
    }

    fn software(&mut self, output: &str, operation: Operation) -> crate::Result<u8> {
        if let Some(client) = &self.rcomp {
            return client
                .apply(output, operation, true)?
                .map(|reading| reading.percent)
                .ok_or_else(|| format!("Software brightness unavailable for {output}").into());
        }

        if let Some(software) = &mut self.software
            && !software.disconnected()
        {
            return run_software(software, output, operation);
        }
        let mut software = SoftwareBrightness::connect(self.display.as_ref())?;
        let result = run_software(&mut software, output, operation);
        self.software = Some(software);
        result
    }

    fn operate(
        &mut self,
        output: &str,
        backend: &dyn BacklightBackend,
        operation: Operation,
    ) -> crate::Result<Reading> {
        if let Some(client) = &self.rcomp {
            if let Some(reading) = client.apply(output, operation, false)? {
                return Ok(reading);
            }
        } else if let Some(paths) = &self.compositor
            && let Some(nits) = hdr_level(paths, output)
        {
            if let Some(software) = &mut self.software
                && !software.disconnected()
            {
                // The software dimmer is optional here. A failure to read
                // or reset it must not take the HDR path down with it.
                match software.read(output) {
                    Ok(level) if level < 100 => {
                        if let Err(error) = software.set(output, 100) {
                            log::warn!(
                                "could not reset the software brightness for {output}: {error}"
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        log::warn!("could not read the software brightness for {output}: {error}");
                    }
                }
            }
            let nits = match operation.target(hdr_percent(nits)) {
                Some(percent) if percent != hdr_percent(nits) => set_hdr_level(
                    paths,
                    output,
                    HDR_MIN_NITS + u32::from(percent) * HDR_STEP_NITS,
                )?,
                _ => nits,
            };
            return Ok(Reading {
                percent: hdr_percent(nits),
                software: true,
                hdr_nits: Some(nits),
            });
        }

        let fallback = |percent| Reading {
            percent,
            software: true,
            hdr_nits: None,
        };
        let hardware = |percent| Reading {
            percent,
            software: false,
            hdr_nits: None,
        };
        match target(output, backend, self.use_ddc) {
            Target::Native(device) => {
                if let Some(level) = requested_level(&device, operation)
                    && level != device.current
                {
                    backend.write_level(&device.name, level)?;
                    return backlight::discover_with(backend)
                        .into_iter()
                        .find(|updated| updated.name == device.name)
                        .map(|updated| hardware(updated.percentage()))
                        .ok_or_else(|| "Backlight disconnected".into());
                }
                Ok(hardware(device.percentage()))
            }
            Target::Ddc(bus) => {
                if self.failed_ddc.get(output) != Some(&bus) {
                    match read_ddc(bus) {
                        Ok(device) => return apply_ddc(bus, &device, operation).map(hardware),
                        Err(error) => {
                            log::warn!("DDC brightness unavailable for {output}: {error}");
                            self.failed_ddc.insert(output.to_owned(), bus);
                        }
                    }
                }
                self.software(output, operation).map(fallback)
            }
            Target::Software => self.software(output, operation).map(fallback),
        }
    }
}

pub(in crate::services) fn rcomp_hdr(nits: f32, operation: Operation) -> Reading {
    let span = SDR_WHITE_MAX_NITS - SDR_WHITE_MIN_NITS;
    let nits = nits.clamp(SDR_WHITE_MIN_NITS, SDR_WHITE_MAX_NITS);
    let current = ((nits - SDR_WHITE_MIN_NITS) / span * 100.0).round() as u8;
    let percent = operation.target(current).unwrap_or(current);
    let nits = if percent == current {
        nits
    } else {
        SDR_WHITE_MIN_NITS + span * f32::from(percent) / 100.0
    };
    Reading {
        percent,
        software: true,
        hdr_nits: Some(nits.round() as u32),
    }
}

fn run_software(
    software: &mut SoftwareBrightness,
    output: &str,
    operation: Operation,
) -> crate::Result<u8> {
    match operation {
        Operation::Read => software.read(output),
        Operation::Adjust(delta) => software.adjust(output, delta),
        Operation::Set(percent) => software.set(output, percent),
    }
}

fn confirm_ddc_level(requested: u32, reading: &BacklightDevice) -> crate::Result<u8> {
    if reading.current != requested {
        return Err(format!(
            "Display reported {} instead of the requested brightness {requested}",
            reading.current
        )
        .into());
    }
    Ok(reading.percentage())
}

fn requested_level(device: &BacklightDevice, operation: Operation) -> Option<u32> {
    let percent = operation.target(device.percentage())?;
    Some(backlight::percentage_to_level(device, percent))
}

fn apply_ddc(bus: u32, device: &BacklightDevice, operation: Operation) -> crate::Result<u8> {
    if let Some(level) = requested_level(device, operation)
        && level != device.current
    {
        ddc(bus, &["setvcp", "10", &level.to_string()])?;
        return confirm_ddc_level(level, &read_ddc(bus)?);
    }
    Ok(device.percentage())
}

fn hdr_percent(nits: u32) -> u8 {
    let nits = nits.clamp(HDR_MIN_NITS, HDR_MAX_NITS) - HDR_MIN_NITS;
    ((nits + HDR_STEP_NITS / 2) / HDR_STEP_NITS) as u8
}

fn hdr_level(paths: &SocketPaths, output: &str) -> Option<u32> {
    let nits = hyprland::hdr_white_level(paths, output).ok().flatten()?;
    // Only simple connector names can appear in the Lua literal.
    if output.is_empty()
        || !output
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    // The config knows the rule selector. The connector need not be the selector.
    let probe = format!(
        "/repl type(rshell_sdr_white) == 'function' and rshell_sdr_white('{output}') == true"
    );
    (hyprland::request(paths, &probe).ok()?.trim() == "true").then_some(nits)
}

fn set_hdr_level(paths: &SocketPaths, output: &str, nits: u32) -> crate::Result<u32> {
    let command = format!(
        "/eval assert(rshell_sdr_white('{output}', {nits}) == true, 'SDR white level unavailable')"
    );
    let reply = hyprland::request(paths, &command)?;
    if reply.trim() != "ok" {
        return Err(format!("Could not set SDR white level: {}", reply.trim()).into());
    }

    // Hyprland applies a monitor rule on its render loop. Give it time to
    // apply and read the actual value back on the backlight worker.
    for _ in 0..10 {
        if hyprland::hdr_white_level(paths, output)? == Some(nits) {
            return Ok(nits);
        }
        std::thread::park_timeout(HDR_RECHECK);
    }
    Err("Hyprland did not confirm the SDR white level".into())
}

#[expect(clippy::disallowed_methods, reason = "legacy: lane 9")]
fn target(output: &str, backend: &dyn BacklightBackend, use_ddc: bool) -> Target {
    let Some(connector) =
        connector(Path::new("/sys/class/drm"), output).and_then(|path| path.canonicalize().ok())
    else {
        return Target::Software;
    };
    let devices = backlight::discover_with(backend);
    if let Some(device) = devices.into_iter().find(|device| {
        Path::new(backlight::BACKLIGHT_ROOT)
            .join(&device.name)
            .join("device")
            .canonicalize()
            .is_ok_and(|path| path == connector)
    }) {
        return Target::Native(device);
    }
    if !use_ddc {
        return Target::Software;
    }
    fs::read_link(connector.join("ddc"))
        .ok()
        .and_then(|link| {
            link.file_name()?
                .to_str()?
                .strip_prefix("i2c-")?
                .parse::<u32>()
                .ok()
        })
        .filter(|bus| Path::new(&format!("/dev/i2c-{bus}")).exists())
        .map_or(Target::Software, Target::Ddc)
}

#[expect(clippy::disallowed_methods, reason = "legacy: lane 9")]
fn connector(root: &Path, output: &str) -> Option<PathBuf> {
    let mut connectors = fs::read_dir(root)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.split_once('-'))
                .is_some_and(|(card, name)| card.starts_with("card") && name == output)
                && fs::read_to_string(entry.path().join("status"))
                    .is_ok_and(|value| value.trim() == "connected")
        });
    let connector = connectors.next()?;
    connectors.next().is_none().then(|| connector.path())
}

fn ddc(bus: u32, operation: &[&str]) -> crate::Result<String> {
    let args = ["--bus", &bus.to_string(), "--terse"]
        .into_iter()
        .chain(operation.iter().copied())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    super::volume::run_bounded("ddcutil", &args, DDC_TIMEOUT).map_err(|error| {
        let error = error.to_string();
        let detail = error
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("No response");
        format!("DDC brightness failed: {detail}").into()
    })
}

fn read_ddc(bus: u32) -> crate::Result<BacklightDevice> {
    let response = ddc(bus, &["getvcp", "10"])?;
    let (current, max_brightness) =
        parse_ddc(&response).ok_or("Display does not report DDC brightness")?;
    Ok(BacklightDevice {
        name: format!("i2c-{bus}"),
        current,
        max_brightness,
    })
}

fn parse_ddc(response: &str) -> Option<(u32, u32)> {
    response.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if fields.next()? != "VCP" || fields.next()? != "10" || fields.next()? != "C" {
            return None;
        }
        let current = fields.next()?.parse().ok()?;
        let max = fields.next()?.parse().ok()?;
        (max > 0 && current <= max && max <= u32::from(u16::MAX)).then_some((current, max))
    })
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use crate::services::display_socket::Decoy;

    /// An output that no DRM connector is named after, so only software
    /// brightness can dim it.
    const OUTPUT_WITHOUT_CONNECTOR: &str = "rshell-test-no-connector";

    #[test]
    fn test_services_display_brightness_read_software_without_a_display_is_an_error() -> Result<()>
    {
        // -- Setup & Fixtures
        // A shell built for a test has no display to hand over.
        let mut displays = DisplayBrightness::new(None, None);

        // -- Exec
        let reading = displays.read(OUTPUT_WITHOUT_CONNECTOR, &backlight::SysfsBackend);

        // -- Check
        let error = reading.err().ok_or("Should fail without a display")?;
        assert_eq!(error.to_string(), "Could not find wayland compositor");

        Ok(())
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "legacy: lane 9")]
    fn test_services_display_brightness_read_software_connects_to_the_display_it_is_handed()
    -> Result<()> {
        // -- Setup & Fixtures
        let decoy = Decoy::new("brightness")?;
        let socket = decoy.socket.clone();

        // -- Exec
        // The read waits for the compositor's answer, so it runs on a thread
        // while the decoy takes the connection and closes it.
        let reading = std::thread::Builder::new().spawn(move || {
            DisplayBrightness::new(Some(socket), None)
                .read(OUTPUT_WITHOUT_CONNECTOR, &backlight::SysfsBackend)
                .map_err(|error| error.to_string())
        })?;
        let connected = decoy.connected_within(Duration::from_secs(5));
        let reading = reading.join().map_err(|_| "Should join the read")?;

        // -- Check
        assert!(connected, "Should connect to the display it was handed");
        assert!(reading.is_err(), "Should fail when the display goes away");

        Ok(())
    }

    #[test]
    fn test_services_display_brightness_hdr_percent_spans_the_white_level_range() -> Result<()> {
        // -- Exec & Check
        assert_eq!(hdr_percent(10), 0);
        assert_eq!(hdr_percent(40), 0);
        assert_eq!(hdr_percent(80), 20);
        assert_eq!(hdr_percent(203), 82);
        assert_eq!(hdr_percent(240), 100);
        assert_eq!(hdr_percent(300), 100);

        Ok(())
    }

    #[test]
    fn test_services_display_brightness_rcomp_hdr_rounds_and_preserves_current_nits() -> Result<()>
    {
        // -- Exec & Check
        for operation in [Operation::Read, Operation::Set(29), Operation::Adjust(0)] {
            let reading = rcomp_hdr(203.6, operation);
            assert_eq!(
                reading,
                Reading {
                    percent: 29,
                    software: true,
                    hdr_nits: Some(204),
                }
            );
        }

        Ok(())
    }

    #[test]
    fn test_services_display_brightness_rcomp_hdr_maps_changes_to_white_level() -> Result<()> {
        // -- Exec & Check
        assert_eq!(rcomp_hdr(20.0, Operation::Read).hdr_nits, Some(80));
        assert_eq!(rcomp_hdr(700.0, Operation::Read).hdr_nits, Some(500));
        assert_eq!(rcomp_hdr(203.0, Operation::Set(0)).hdr_nits, Some(80));
        assert_eq!(rcomp_hdr(203.0, Operation::Set(100)).hdr_nits, Some(500));
        let reading = rcomp_hdr(203.0, Operation::Adjust(4));
        assert_eq!(reading.percent, 33);
        assert_eq!(reading.hdr_nits, Some(219));

        Ok(())
    }

    #[test]
    fn test_services_display_brightness_requested_level_sets_absolute_percent() -> Result<()> {
        // -- Setup & Fixtures
        let device = BacklightDevice {
            name: "panel".into(),
            current: 480,
            max_brightness: 19200,
        };

        // -- Exec & Check
        assert_eq!(requested_level(&device, Operation::Set(20)), Some(3840));
        assert_eq!(requested_level(&device, Operation::Adjust(20)), Some(4416));
        assert_eq!(requested_level(&device, Operation::Read), None);

        Ok(())
    }

    #[test]
    fn test_services_display_brightness_confirm_ddc_level_requires_matching_readback() -> Result<()>
    {
        // -- Setup & Fixtures
        let mut reading = BacklightDevice {
            name: "i2c-1".into(),
            current: 0,
            max_brightness: 100,
        };

        // -- Exec & Check
        assert!(confirm_ddc_level(100, &reading).is_err());
        reading.current = 100;
        assert_eq!(confirm_ddc_level(100, &reading).ok(), Some(100));

        Ok(())
    }

    #[test]
    fn test_services_display_brightness_parse_ddc_only_valid_responses() -> Result<()> {
        // -- Exec & Check
        assert_eq!(parse_ddc("warning\nVCP 10 C 80 200\n"), Some((80, 200)));
        assert_eq!(parse_ddc("VCP 10 ERR"), None);
        assert_eq!(parse_ddc("VCP 12 C 80 200"), None);
        assert_eq!(parse_ddc("VCP 10 C 50 0"), None);

        Ok(())
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "legacy: lane 9")]
    fn test_services_display_brightness_connector_resolves_exact_connected_output() -> Result<()> {
        // -- Setup & Fixtures
        let root = std::env::temp_dir().join(format!("rshell-brightness-{}", std::process::id()));
        for (name, status) in [
            ("card0-HDMI-A-1", "disconnected"),
            ("card1-HDMI-A-1", "connected"),
            ("card1-HDMI-A-10", "connected"),
            ("card1-eDP-1", "connected"),
        ] {
            let path = root.join(name);
            fs::create_dir_all(&path)?;
            fs::write(path.join("status"), status)?;
        }

        // -- Exec & Check
        assert_eq!(
            connector(&root, "HDMI-A-1"),
            Some(root.join("card1-HDMI-A-1"))
        );
        assert_eq!(connector(&root, "eDP-1"), Some(root.join("card1-eDP-1")));
        assert_eq!(connector(&root, "DP-1"), None);
        fs::write(root.join("card0-HDMI-A-1/status"), "connected")?;
        assert_eq!(connector(&root, "HDMI-A-1"), None);
        fs::remove_dir_all(root)?;

        Ok(())
    }
}

// endregion: --- Tests
