//! Providers for indexed files and external application search.

use std::collections::HashMap;
use std::time::Duration;

use async_process::Command;
use url::Url;
use zbus::connection::Builder;
use zbus::names::OwnedBusName;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::{Error, Result};

const PLUGIN_INTERFACE: &str = "org.gnome.Shell.SearchProvider2";

#[derive(Clone)]
pub struct FileMatch {
    pub uri: String,
    pub name: String,
    pub location: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plugin {
    bus: OwnedBusName,
    path: OwnedObjectPath,
}

pub struct PluginMatch {
    pub id: String,
    pub name: String,
    pub plugin: Plugin,
}

pub async fn search_files(query: &str) -> Result<Vec<FileMatch>> {
    let output = Command::new("localsearch")
        .args(["search", "--files", "--limit=8", "--"])
        .args(query.split_whitespace())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(Error::custom_from_err)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(Error::custom(
            detail.trim().chars().take(400).collect::<String>(),
        ));
    }
    Ok(file_matches(&String::from_utf8_lossy(&output.stdout)))
}

pub async fn open_file(uri: &str) -> Result<()> {
    let output = Command::new("gio")
        .args(["open", "--", uri])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(Error::custom_from_err)?;
    if output.status.success() {
        return Ok(());
    }
    let status = output.status;
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail: String = detail.trim().chars().take(400).collect();
    Err(Error::custom(format!(
        "gio open exited with {status}: {detail}"
    )))
}

impl Plugin {
    /// Read the explicit allowlist. A provider receives search terms only
    /// when its bus name and object path are in this list.
    pub fn configured() -> Vec<Self> {
        std::env::var("RSHELL_SEARCH_PROVIDERS")
            .ok()
            .map_or_else(Vec::new, |value| configured_plugins(&value))
    }

    pub fn label(&self) -> &str {
        self.bus.as_str()
    }

    pub fn object_path(&self) -> &str {
        self.path.as_str()
    }

    pub async fn search(&self, terms: &[&str]) -> Result<Vec<PluginMatch>> {
        let connection = plugin_connection().await?;
        let proxy = self.proxy(&connection).await?;
        let mut ids: Vec<String> = proxy
            .call("GetInitialResultSet", &(terms,))
            .await
            .map_err(Error::custom_from_err)?;
        ids.truncate(4);
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let meta: Vec<HashMap<String, OwnedValue>> = proxy
            .call("GetResultMetas", &(&ids,))
            .await
            .map_err(Error::custom_from_err)?;
        Ok(meta
            .into_iter()
            .take(ids.len())
            .filter_map(|mut item| {
                let id = String::try_from(item.remove("id")?).ok()?;
                let name = String::try_from(item.remove("name")?).ok()?;
                (ids.contains(&id) && !name.trim().is_empty()).then(|| PluginMatch {
                    id,
                    name,
                    plugin: self.clone(),
                })
            })
            .collect())
    }

    pub async fn activate(&self, id: &str, terms: &[&str]) -> Result<()> {
        let connection = plugin_connection().await?;
        self.proxy(&connection)
            .await?
            .call("ActivateResult", &(id, terms, 0_u32))
            .await
            .map_err(Error::custom_from_err)
    }

    async fn proxy<'a>(&self, connection: &'a zbus::Connection) -> Result<zbus::Proxy<'a>> {
        zbus::Proxy::new(
            connection,
            self.bus.clone(),
            self.path.clone(),
            PLUGIN_INTERFACE,
        )
        .await
        .map_err(Error::custom_from_err)
    }
}

// region:    --- Support

async fn plugin_connection() -> Result<zbus::Connection> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").map_err(Error::custom_from_err)?;
    Builder::address(address.as_str())
        .map_err(Error::custom_from_err)?
        .method_timeout(Duration::from_millis(700))
        .build()
        .await
        .map_err(Error::custom_from_err)
}

fn configured_plugins(value: &str) -> Vec<Plugin> {
    let mut plugins = Vec::new();
    for entry in value.split(',').take(16) {
        let Some((bus, path)) = entry.trim().split_once('@') else {
            continue;
        };
        if let (Ok(bus), Ok(path)) = (
            OwnedBusName::try_from(bus.to_owned()),
            OwnedObjectPath::try_from(path.to_owned()),
        ) {
            let plugin = Plugin { bus, path };
            if !plugins.contains(&plugin) {
                plugins.push(plugin);
            }
        }
        if plugins.len() == 4 {
            break;
        }
    }
    plugins
}

fn file_matches(stdout: &str) -> Vec<FileMatch> {
    stdout
        .lines()
        .filter_map(|line| {
            let uri = Url::parse(line.trim()).ok()?;
            if uri.scheme() != "file"
                || uri.has_host()
                || uri.query().is_some()
                || uri.fragment().is_some()
            {
                return None;
            }
            let path = uri.to_file_path().ok()?;
            Some(FileMatch {
                name: path.file_name()?.to_string_lossy().into_owned(),
                location: path.parent()?.display().to_string(),
                uri: uri.into(),
            })
        })
        .take(8)
        .collect()
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_services_launcher_search_file_matches_accepts_local_uris_only() -> Result<()> {
        // -- Setup & Fixtures
        let output =
            "Files:\nfile:///tmp/My%20Note.txt\nhttps://example.org/a\nfile://host/tmp/note\n";
        // -- Exec
        let hits = file_matches(output);
        // -- Check
        let hit = hits.first().ok_or("Should contain a local file")?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hit.name, "My Note.txt");
        assert_eq!(hit.location, "/tmp");
        Ok(())
    }

    #[test]
    fn test_services_launcher_search_configured_plugins_skips_bad_and_repeated_entries()
    -> Result<()> {
        // -- Setup & Fixtures
        let config = "invalid,org.example.Test@/org/example/Test,org.example.Test@/org/example/Test,org.example.Second@/wrong-dot.path";
        // -- Exec & Check
        assert_eq!(configured_plugins(config).len(), 1);
        Ok(())
    }
    #[test]
    #[ignore = "needs a private D-Bus session"]
    fn test_services_launcher_search_plugin_search_and_activate_round_trip() -> Result<()> {
        // -- Setup & Fixtures
        futures_lite::future::block_on(async {
            let activations = async_channel::bounded(1);
            let _server = Builder::session()
                .map_err(Error::custom_from_err)?
                .name("org.example.RshellSearchFixture")
                .map_err(Error::custom_from_err)?
                .serve_at("/org/example/RshellSearchFixture", Fixture(activations.0))
                .map_err(Error::custom_from_err)?
                .build()
                .await
                .map_err(Error::custom_from_err)?;
            let plugins = configured_plugins(
                "org.example.RshellSearchFixture@/org/example/RshellSearchFixture",
            );
            let plugin = plugins.first().ok_or("Should contain the fixture plugin")?;

            // -- Exec
            let hits = plugin.search(&["needle"]).await?;
            let hit = hits.first().ok_or("Should contain the fixture result")?;
            plugin.activate(&hit.id, &["needle"]).await?;

            // -- Check
            assert_eq!(hits.len(), 1);
            assert_eq!(hit.name, "Fixture result");
            assert_eq!(
                activations.1.try_recv().map_err(Error::custom_from_err)?,
                ("fixture".to_owned(), vec!["needle".to_owned()]),
            );
            Ok(())
        })
    }

    // -- Test Support

    struct Fixture(async_channel::Sender<(String, Vec<String>)>);

    #[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
    impl Fixture {
        fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
            if terms == ["needle"] {
                vec!["fixture".to_owned()]
            } else {
                Vec::new()
            }
        }

        fn get_result_metas(&self, ids: Vec<String>) -> Vec<HashMap<String, OwnedValue>> {
            ids.into_iter()
                .map(|id| {
                    HashMap::from([
                        ("id".to_owned(), zbus::zvariant::Str::from(id).into()),
                        (
                            "name".to_owned(),
                            zbus::zvariant::Str::from("Fixture result").into(),
                        ),
                    ])
                })
                .collect()
        }

        fn activate_result(&self, id: String, terms: Vec<String>, _timestamp: u32) {
            let _ = self.0.try_send((id, terms));
        }
    }
}

// endregion: --- Tests
