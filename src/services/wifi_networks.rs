//! Visible Wi-Fi networks and connection requests through NetworkManager.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::services::volume::run_bounded;
use crate::{Error, Result};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub security: String,
    pub strength: u8,
    pub connected: bool,
    bssid: String,
}

pub enum Action {
    Refresh,
    Connect(Network),
}

/// Query or connect on a background worker. NetworkManager owns credentials.
pub fn run(action: Option<Action>) -> Result<Vec<Network>> {
    run_with(action, command)
}

fn run_with(
    action: Option<Action>,
    mut run_command: impl FnMut(&[&str], Duration) -> Result<String>,
) -> Result<Vec<Network>> {
    let rescan = match action {
        Some(Action::Refresh) => "yes",
        _ => "auto",
    };
    if let Some(Action::Connect(network)) = &action {
        run_command(
            &["--wait", "20", "device", "wifi", "connect", &network.bssid],
            Duration::from_secs(22),
        )?;
    }
    let list = run_command(
        &[
            "--terse",
            "--escape",
            "yes",
            "--fields",
            "IN-USE,SSID,BSSID,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
            "--rescan",
            rescan,
        ],
        Duration::from_secs(8),
    )?;
    let networks = parse_networks(&list);
    if let Some(Action::Connect(network)) = action
        && !networks.iter().any(|candidate| {
            candidate.connected
                && candidate.ssid == network.ssid
                && candidate.security == network.security
        })
    {
        return Err(Error::custom(
            "NetworkManager did not confirm the Wi-Fi connection",
        ));
    }
    Ok(networks)
}

fn command(args: &[&str], timeout: Duration) -> Result<String> {
    run_bounded(
        "nmcli",
        &args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>(),
        timeout,
    )
}

fn parse_networks(output: &str) -> Vec<Network> {
    let mut by_network: BTreeMap<_, Network> = BTreeMap::new();
    for network in output.lines().filter_map(parse_network) {
        let key = (network.ssid.clone(), network.security.clone());
        let entry = by_network.entry(key).or_insert_with(|| network.clone());
        if (network.connected, network.strength) > (entry.connected, entry.strength) {
            *entry = network;
        }
    }
    let mut networks: Vec<_> = by_network.into_values().collect();
    networks.sort_by_key(|network| std::cmp::Reverse((network.connected, network.strength)));
    networks
}

fn parse_network(line: &str) -> Option<Network> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(character) = chars.next() {
        match character {
            ':' => fields.push(String::new()),
            '\\' => fields.last_mut()?.push(chars.next()?),
            _ => fields.last_mut()?.push(character),
        }
    }
    let [active, ssid, bssid, strength, security]: [String; 5] = fields.try_into().ok()?;
    if ssid.is_empty()
        || bssid.len() != 17
        || !bssid
            .split(':')
            .all(|octet| octet.len() == 2 && octet.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return None;
    }
    Some(Network {
        ssid,
        bssid,
        strength: strength.parse::<u8>().ok()?.min(100),
        security,
        connected: active == "*",
    })
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    const AVAILABLE: &str = r":Cafe\:Lab:00\:AA\:BB\:CC\:DD\:02:91:WPA2";
    const CONNECTED: &str = r"*:Cafe\:Lab:00\:AA\:BB\:CC\:DD\:02:91:WPA2";

    #[test]
    fn test_services_wifi_networks_run_with_confirmed_connection() -> Result<()> {
        // -- Setup & Fixtures
        let target = parse_network(AVAILABLE).ok_or("Should read the fixture access point")?;
        let mut calls = Vec::new();

        // -- Exec
        let result = run_with(Some(Action::Connect(target)), |args, timeout| {
            calls.push((
                args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>(),
                timeout,
            ));
            Ok(if args.contains(&"connect") {
                ""
            } else {
                CONNECTED
            }
            .to_owned())
        })?;

        // -- Check
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].0,
            [
                "--wait",
                "20",
                "device",
                "wifi",
                "connect",
                "00:AA:BB:CC:DD:02"
            ]
        );
        assert!(calls[1].0.iter().any(|argument| argument == "list"));
        assert!(result.first().is_some_and(|network| network.connected));
        Ok(())
    }

    #[test]
    fn test_services_wifi_networks_run_with_reports_rejected_or_unconfirmed_connection()
    -> Result<()> {
        // -- Setup & Fixtures
        let target = parse_network(AVAILABLE).ok_or("Should read the fixture access point")?;

        // -- Exec & Check
        let rejected = run_with(Some(Action::Connect(target.clone())), |_, _| {
            Err("Activation denied".into())
        });
        assert_eq!(
            rejected
                .err()
                .ok_or("Should report activation denial")?
                .to_string(),
            "Activation denied"
        );
        let unconfirmed = run_with(Some(Action::Connect(target)), |_, _| {
            Ok(AVAILABLE.to_owned())
        });
        assert!(unconfirmed.is_err());
        Ok(())
    }

    #[test]
    fn test_services_wifi_networks_parse_networks_keeps_the_connected_access_point() -> Result<()> {
        // -- Exec
        let networks = parse_networks(concat!(
            r":Cafe\:Lab\\Guest:00\:AA\:BB\:CC\:DD\:02:91:WPA2",
            "\n",
            r"*:Cafe\:Lab\\Guest:00\:AA\:BB\:CC\:DD\:01:49:WPA2",
            "\n",
            r":Cafe\:Lab\\Guest:00\:AA\:BB\:CC\:DD\:03:63:--",
            "\n",
            r":invalid:signal:bad:--",
        ));

        // -- Check
        assert_eq!(networks.len(), 2);
        let active = networks.first().ok_or("Should list the active network")?;
        assert!(active.connected);
        assert_eq!(active.ssid, r"Cafe:Lab\Guest");
        assert_eq!(active.bssid, "00:AA:BB:CC:DD:01");
        assert_eq!(active.strength, 49);
        assert_eq!(networks[1].security, "--");

        Ok(())
    }
}

// endregion: --- Tests
