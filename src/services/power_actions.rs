//! System power actions through the logind policy and inhibitor checks.

use std::time::Duration;

use zbus::{Connection, Proxy, connection::Builder};

use crate::{Error, Result};

const DESTINATION: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const INTERFACE: &str = "org.freedesktop.login1.Manager";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Suspend,
    Restart,
    ShutDown,
}

impl Action {
    pub const ALL: [Self; 3] = [Self::Suspend, Self::Restart, Self::ShutDown];

    fn capability_method(self) -> &'static str {
        match self {
            Self::Suspend => "CanSuspend",
            Self::Restart => "CanReboot",
            Self::ShutDown => "CanPowerOff",
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Restart => "Reboot",
            Self::ShutDown => "PowerOff",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Capability {
    Available,
    Authentication,
    Inhibited,
    Denied,
    #[default]
    Unavailable,
}

impl Capability {
    pub fn can_request(self) -> bool {
        matches!(self, Self::Available | Self::Authentication)
    }

    fn from_reply(reply: &str) -> Self {
        match reply {
            "yes" => Self::Available,
            "challenge" => Self::Authentication,
            "inhibited" | "inhibitor-blocked" | "challenge-inhibitor-blocked" => Self::Inhibited,
            "no" => Self::Denied,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Debug, Default)]
pub struct Capabilities {
    suspend: Capability,
    restart: Capability,
    shut_down: Capability,
}

impl Capabilities {
    pub fn get(&self, action: Action) -> Capability {
        match action {
            Action::Suspend => self.suspend,
            Action::Restart => self.restart,
            Action::ShutDown => self.shut_down,
        }
    }
}

pub async fn read() -> Result<Capabilities> {
    let connection = Builder::system()?
        .method_timeout(Duration::from_secs(2))
        .build()
        .await?;
    let proxy = manager(&connection).await?;
    let (suspend, (restart, shut_down)) = futures_lite::future::zip(
        capability(&proxy, Action::Suspend),
        futures_lite::future::zip(
            capability(&proxy, Action::Restart),
            capability(&proxy, Action::ShutDown),
        ),
    )
    .await;
    Ok(Capabilities {
        suspend: suspend.unwrap_or_default(),
        restart: restart.unwrap_or_default(),
        shut_down: shut_down.unwrap_or_default(),
    })
}

pub async fn execute(action: Action) -> Result<()> {
    let connection = Builder::system()?
        .method_timeout(Duration::from_secs(90))
        .build()
        .await?;
    request(&manager(&connection).await?, action).await
}

async fn manager(connection: &Connection) -> Result<Proxy<'_>> {
    Ok(Proxy::new(connection, DESTINATION, PATH, INTERFACE).await?)
}

async fn capability(proxy: &Proxy<'_>, action: Action) -> Result<Capability> {
    let reply: String = proxy.call(action.capability_method(), &()).await?;
    Ok(Capability::from_reply(&reply))
}

async fn request(proxy: &Proxy<'_>, action: Action) -> Result<()> {
    let state = capability(proxy, action).await?;
    if !state.can_request() {
        return Err(Error::custom(match state {
            Capability::Inhibited => "logind is holding a power inhibitor",
            Capability::Denied => "logind denied this power action",
            _ => "logind reports this power action as unavailable",
        }));
    }
    proxy.call::<_, _, ()>(action.method(), &(true,)).await?;
    Ok(())
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    #[test]
    fn test_services_power_actions_capability_from_reply_respects_inhibitors() -> Result<()> {
        // -- Exec & Check
        assert!(Capability::from_reply("yes").can_request());
        assert!(Capability::from_reply("challenge").can_request());
        for reply in [
            "inhibited",
            "inhibitor-blocked",
            "challenge-inhibitor-blocked",
        ] {
            assert_eq!(Capability::from_reply(reply), Capability::Inhibited);
            assert!(!Capability::from_reply(reply).can_request());
        }
        for reply in ["na", "no", "unknown"] {
            assert!(!Capability::from_reply(reply).can_request());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires dbus-run-session"]
    fn test_services_power_actions_request_uses_only_the_permitted_action() -> Result<()> {
        futures_lite::future::block_on(async {
            // -- Setup & Fixtures
            let calls = Arc::new(AtomicUsize::new(0));
            let _server = Builder::session()?
                .name(DESTINATION)?
                .serve_at(PATH, Fixture(calls.clone()))?
                .build()
                .await?;
            let client = Builder::session()?
                .method_timeout(Duration::from_secs(2))
                .build()
                .await?;
            let proxy = manager(&client).await?;

            // -- Exec & Check
            assert!(request(&proxy, Action::ShutDown).await.is_err());
            assert_eq!(calls.load(Ordering::Relaxed), 0);
            request(&proxy, Action::Restart).await?;
            assert_eq!(calls.load(Ordering::Relaxed), 1);

            Ok(())
        })
    }

    struct Fixture(Arc<AtomicUsize>);

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Fixture {
        fn can_power_off(&self) -> &str {
            "inhibited"
        }

        fn can_reboot(&self) -> &str {
            "challenge"
        }

        fn power_off(&self, _interactive: bool) {
            self.0.fetch_add(10, Ordering::Relaxed);
        }

        fn reboot(&self, interactive: bool) {
            self.0
                .fetch_add(if interactive { 1 } else { 100 }, Ordering::Relaxed);
        }
    }
}

// endregion: --- Tests
