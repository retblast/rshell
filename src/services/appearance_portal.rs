//! The accent-only Settings backend for xdg-desktop-portal.
//! The portal frontend owns the public desktop name and merges other backends.

use std::collections::HashMap;

use zbus::interface;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::Value;

pub(super) const PATH: &str = "/org/freedesktop/portal/desktop";
const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "accent-color";

type SettingsMap = HashMap<&'static str, HashMap<&'static str, Value<'static>>>;

pub(super) struct Settings(pub(super) Box<dyn Fn() -> u32 + Send + Sync>);

#[interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<Value<'static>> {
        if namespace == NAMESPACE && key == KEY {
            Ok(value((self.0)()))
        } else {
            Err(zbus::fdo::Error::UnknownProperty("Unknown setting".into()))
        }
    }

    fn read_all(&self, namespaces: Vec<String>) -> SettingsMap {
        if namespaces.is_empty() || namespaces.iter().any(|name| matches_namespace(name)) {
            HashMap::from([(NAMESPACE, HashMap::from([(KEY, value((self.0)()))]))])
        } else {
            HashMap::new()
        }
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Value<'_>,
    ) -> zbus::Result<()>;
}

pub(super) async fn changed(bus: &zbus::Connection, rgb: u32) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(bus, PATH)?;
    Settings::setting_changed(&emitter, NAMESPACE, KEY, value(rgb)).await
}

fn matches_namespace(name: &str) -> bool {
    name.is_empty()
        || name == "*"
        || name == NAMESPACE
        || name.strip_suffix(".*").is_some_and(|prefix| {
            NAMESPACE
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
        })
}

fn value(rgb: u32) -> Value<'static> {
    let [_, r, g, b] = rgb.to_be_bytes();
    let channel = |byte: u8| f64::from(byte) / 255.;
    Value::from((channel(r), channel(g), channel(b)))
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn test_services_appearance_portal_read_all_filters_namespaces() -> Result<()> {
        // -- Setup & Fixtures
        let settings = Settings(Box::new(|| 0x0080ff));

        // -- Exec & Check
        let expected = Value::from((0.0, 128.0 / 255.0, 1.0));
        assert_eq!(settings.read(NAMESPACE, KEY)?, expected);
        assert!(settings.read(NAMESPACE, "color-scheme").is_err());
        assert!(settings.read("org.example", KEY).is_err());
        for names in [
            vec![],
            vec![""],
            vec!["*"],
            vec!["org.*"],
            vec!["other", NAMESPACE],
        ] {
            let result = settings.read_all(names.into_iter().map(String::from).collect());
            assert_eq!(result[NAMESPACE][KEY], expected);
        }
        for name in ["org.free.*", "org.freedesktop", "org.*.appearance"] {
            assert!(settings.read_all(vec![name.into()]).is_empty());
        }
        Ok(())
    }
}

// endregion: --- Tests
