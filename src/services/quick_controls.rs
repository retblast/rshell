//! Radio, power-profile, and session controls for the system menu.

use std::{collections::HashMap, time::Duration};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder, fdo::ObjectManagerProxy},
    proxy::CacheProperties,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use super::bluetooth_agent::{self, Prompt};
use super::hyprland::{self, DispatchSyntax, SocketPaths};
use crate::Result;

const NM: &str = "org.freedesktop.NetworkManager";
const POWER: &str = "org.freedesktop.UPower.PowerProfiles";
const POWER_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";

#[derive(Default)]
pub struct State {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub devices: Vec<BluetoothDevice>,
    pub power: Option<String>,
    pub profiles: Vec<String>,
}

pub struct BluetoothDevice {
    pub path: OwnedObjectPath,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Clone, Copy)]
pub enum DeviceAction {
    Connect,
    Disconnect,
}

pub enum Action {
    Pair(OwnedObjectPath, async_channel::Sender<Option<Prompt>>),
    RadioOrPower(RadioOrPower),
    Session(SessionAction),
}

pub enum RadioOrPower {
    Wifi(bool),
    Bluetooth(bool),
    Scan,
    Device(OwnedObjectPath, DeviceAction),
    Power(String),
}

pub enum SessionAction {
    Lock,
    LogOut,
}

fn proxy<'a>(
    bus: &Connection,
    destination: &'static str,
    path: &'a str,
    interface: &'static str,
) -> zbus::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::new(bus)
        .destination(destination)?
        .path(path)?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
}

fn wifi(bus: &Connection) -> zbus::Result<Proxy<'static>> {
    proxy(bus, NM, "/org/freedesktop/NetworkManager", NM)
}

fn power(bus: &Connection) -> zbus::Result<Proxy<'static>> {
    proxy(bus, POWER, POWER_PATH, POWER).or_else(|_| legacy_power(bus))
}

fn legacy_power(bus: &Connection) -> zbus::Result<Proxy<'static>> {
    proxy(
        bus,
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
    )
}

fn bluetooth_objects(bus: &Connection) -> zbus::Result<zbus::fdo::ManagedObjects> {
    Ok(ObjectManagerProxy::builder(bus)
        .destination(BLUEZ)?
        .path("/")?
        .build()?
        .get_managed_objects()?)
}

fn bluetooth_path(objects: &zbus::fdo::ManagedObjects) -> zbus::Result<&OwnedObjectPath> {
    objects
        .iter()
        .filter(|(_, interfaces)| interfaces.contains_key(ADAPTER))
        .map(|(path, _)| path)
        .min_by_key(|path| path.as_str())
        .ok_or_else(|| zbus::Error::Failure("Bluetooth adapter unavailable".into()))
}

fn bluetooth_devices(
    objects: &zbus::fdo::ManagedObjects,
    adapter: &OwnedObjectPath,
) -> Vec<BluetoothDevice> {
    let mut devices = Vec::new();

    for (path, interfaces) in objects {
        let Some(properties) = interfaces.get(DEVICE) else {
            continue;
        };
        if properties
            .get("Adapter")
            .and_then(|value| <&zbus::zvariant::ObjectPath<'_>>::try_from(value).ok())
            != Some(&**adapter)
        {
            continue;
        }
        let text = |key: &str| properties.get(key).and_then(|v| <&str>::try_from(v).ok());
        let flag =
            |key: &str| properties.get(key).and_then(|v| bool::try_from(v).ok()) == Some(true);
        let Some(name) = text("Alias").or_else(|| text("Address")) else {
            continue;
        };
        devices.push(BluetoothDevice {
            path: path.clone(),
            name: name.to_owned(),
            paired: flag("Paired"),
            connected: flag("Connected"),
        });
    }
    devices.sort_by(|a, b| {
        (!a.connected, !a.paired, &a.name, a.path.as_str()).cmp(&(
            !b.connected,
            !b.paired,
            &b.name,
            b.path.as_str(),
        ))
    });
    devices
}

#[expect(clippy::disallowed_methods, reason = "legacy: lane 12")]
fn read_profiles(proxy: &Proxy<'_>) -> Vec<String> {
    proxy
        .get_property::<Vec<HashMap<String, OwnedValue>>>("Profiles")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|mut profile| String::try_from(profile.remove("Profile")?).ok())
        .collect()
}

#[expect(clippy::disallowed_methods, reason = "legacy: lane 12")]
fn read(bus: &Connection) -> State {
    let wifi = wifi(bus).ok().and_then(|proxy| {
        let hardware = proxy.get_property::<bool>("WirelessHardwareEnabled").ok()?;
        hardware
            .then(|| proxy.get_property("WirelessEnabled").ok())
            .flatten()
    });
    let bluetooth = bluetooth_objects(bus).ok();
    let adapter_path = bluetooth
        .as_ref()
        .and_then(|objects| bluetooth_path(objects).ok());
    let bluetooth_powered = adapter_path.and_then(|path| {
        proxy(bus, BLUEZ, path.as_str(), ADAPTER)
            .ok()?
            .get_property("Powered")
            .ok()
    });
    let devices = bluetooth
        .as_ref()
        .zip(adapter_path)
        .map(|(objects, adapter)| bluetooth_devices(objects, adapter))
        .unwrap_or_default();
    let power = power(bus)
        .ok()
        .and_then(|proxy| {
            proxy
                .get_property::<String>("ActiveProfile")
                .ok()
                .map(|active| (active, proxy))
        })
        .or_else(|| {
            let proxy = legacy_power(bus).ok()?;
            Some((proxy.get_property("ActiveProfile").ok()?, proxy))
        });
    let (power, profiles) = match power {
        Some((active, proxy)) => (Some(active), read_profiles(&proxy)),
        None => (None, Vec::new()),
    };
    State {
        wifi,
        bluetooth: bluetooth_powered,
        devices,
        power,
        profiles,
    }
}

#[expect(clippy::disallowed_methods, reason = "legacy: lane 12")]
fn apply(bus: &Connection, action: RadioOrPower) -> zbus::Result<()> {
    match action {
        RadioOrPower::Wifi(enabled) => wifi(bus)?.set_property("WirelessEnabled", enabled)?,
        RadioOrPower::Bluetooth(enabled) => {
            let objects = bluetooth_objects(bus)?;
            let path = bluetooth_path(&objects)?;
            proxy(bus, BLUEZ, path.as_str(), ADAPTER)?.set_property("Powered", enabled)?;
        }
        RadioOrPower::Scan => {
            let objects = bluetooth_objects(bus)?;
            let path = bluetooth_path(&objects)?;
            let adapter = proxy(bus, BLUEZ, path.as_str(), ADAPTER)?;
            adapter.call::<_, _, ()>("StartDiscovery", &())?;
            // Keep this connection alive for our discovery session only.
            std::thread::sleep(Duration::from_secs(5));
            adapter.call::<_, _, ()>("StopDiscovery", &())?;
        }
        RadioOrPower::Device(path, action) => {
            let device = proxy(bus, BLUEZ, path.as_str(), DEVICE)?;
            let method = match action {
                DeviceAction::Connect => "Connect",
                DeviceAction::Disconnect => "Disconnect",
            };
            device.call::<_, _, ()>(method, &())?;
        }
        RadioOrPower::Power(profile) => {
            // Use the interface that actually reports a profile on this host.
            let modern = power(bus)?;
            let proxy = if modern.get_property::<String>("ActiveProfile").is_ok() {
                modern
            } else {
                legacy_power(bus)?
            };
            if !read_profiles(&proxy).contains(&profile) {
                return Err(zbus::Error::Failure("Power profile unavailable".into()));
            }
            proxy.set_property("ActiveProfile", profile)?;
        }
    }
    Ok(())
}

#[expect(clippy::disallowed_methods, reason = "legacy: lane 12")]
pub async fn run(action: Option<Action>) -> Result<(Option<State>, Option<crate::Error>)> {
    let action = match action {
        Some(Action::Pair(device, prompts)) => {
            bluetooth_agent::pair(device, prompts).await?;
            None
        }
        Some(Action::Session(SessionAction::Lock)) => return lock_session().map(|()| (None, None)),
        Some(Action::Session(SessionAction::LogOut)) => {
            return logout_hyprland().map(|()| (None, None));
        }
        Some(Action::RadioOrPower(action)) => Some(action),
        None => None,
    };
    let timeout = match &action {
        Some(RadioOrPower::Device(..)) => 25,
        _ => 2,
    };
    let bus = Builder::system()
        .and_then(|builder| builder.method_timeout(Duration::from_secs(timeout)).build())?;
    let error = action
        .and_then(|action| apply(&bus, action).err())
        .map(crate::Error::from);
    Ok((Some(read(&bus)), error))
}

fn lock_session() -> Result<()> {
    match async_process::Command::new("hyprlock").spawn() {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            async_process::Command::new("swaylock")
                .spawn()
                .map_err(|error| {
                    format!("hyprlock was not found and swaylock could not start: {error}")
                })?;
            Ok(())
        }
        Err(error) => Err(format!("Could not start hyprlock: {error}").into()),
    }
}

fn logout_hyprland() -> Result<()> {
    let paths = SocketPaths::from_env().ok_or("Hyprland session unavailable")?;
    let version = hyprland::compositor_version(&paths)?;
    let command = match DispatchSyntax::from_version(&version) {
        DispatchSyntax::Lua => "dispatch hl.dsp.exit()",
        DispatchSyntax::Legacy => "dispatch exit",
    };
    let reply = hyprland::request(&paths, command)?;
    if reply.trim() == "ok" {
        Ok(())
    } else {
        Err(format!("Hyprland rejected the session action: {}", reply.trim()).into())
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;
    use zbus::zvariant::{ObjectPath, Str};

    #[test]
    fn test_services_quick_controls_bluetooth_devices_filters_and_orders() -> Result<()> {
        // -- Setup & Fixtures
        let mut objects = zbus::fdo::ManagedObjects::new();
        let adapter = OwnedObjectPath::try_from("/org/bluez/hci0")?;
        for (radio, name, paired, connected) in [
            ("hci0", "Nearby", false, false),
            ("hci0", "Saved", true, false),
            ("hci0", "Speaker", true, true),
            ("hci1", "Other", true, true),
        ] {
            let path = format!("/org/bluez/{radio}");
            let properties = HashMap::from([
                (
                    "Adapter".to_owned(),
                    OwnedValue::from(ObjectPath::try_from(path.as_str())?),
                ),
                ("Alias".to_owned(), OwnedValue::from(Str::from(name))),
                ("Paired".to_owned(), OwnedValue::from(paired)),
                ("Connected".to_owned(), OwnedValue::from(connected)),
            ]);
            objects.insert(
                OwnedObjectPath::try_from(format!("{path}/dev_{name}"))?,
                HashMap::from([(DEVICE.try_into()?, properties)]),
            );
        }

        // -- Exec
        let devices = bluetooth_devices(&objects, &adapter);

        // -- Check
        let labels: Vec<_> = devices.iter().map(|device| device.name.as_str()).collect();
        assert_eq!(labels, ["Speaker", "Saved", "Nearby"]);
        Ok(())
    }
}

// endregion: --- Tests
