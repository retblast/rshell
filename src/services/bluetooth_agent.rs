//! A private BlueZ agent for one pairing request from the system menu.

use async_channel::Sender;
use zbus::{
    DBusError, interface, message::Header, names::OwnedUniqueName, zvariant::OwnedObjectPath,
};

const PATH: &str = "/org/rshell/Pairing";

pub struct Prompt {
    pub message: String,
    pub input: Option<Input>,
    pub answer: Option<Sender<String>>,
}

#[derive(Clone, Copy)]
pub enum Input {
    Pin,
    Passkey,
}

impl Input {
    pub fn accepts(self, value: &str) -> bool {
        match self {
            Self::Pin => (1..=16).contains(&value.len()) && !value.contains(char::is_control),
            Self::Passkey => {
                (1..=6).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
            }
        }
    }
}

struct Agent {
    pub owner: OwnedUniqueName,
    pub device: OwnedObjectPath,
    pub prompts: Sender<Option<Prompt>>,
}

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error", impl_display = true)]
enum Error {
    Rejected(String),
    Canceled(String),
}

/// Register only for this connection. Closing the page withdraws the request,
/// including when the remote device is waiting for input and no prompt is open.
pub(super) async fn pair(
    device: OwnedObjectPath,
    prompts: Sender<Option<Prompt>>,
) -> zbus::Result<()> {
    let bus = zbus::connection::Builder::system()?
        .method_timeout(std::time::Duration::from_secs(90))
        .build()
        .await?;
    let owner = zbus::fdo::DBusProxy::new(&bus)
        .await?
        .get_name_owner("org.bluez".try_into()?)
        .await?;
    let agent = Agent {
        owner: owner.clone(),
        device: device.clone(),
        prompts: prompts.clone(),
    };
    bus.object_server().at(PATH, agent).await?;
    let manager = zbus::Proxy::new(
        &bus,
        owner.as_str(),
        "/org/bluez",
        "org.bluez.AgentManager1",
    )
    .await?;
    let remote =
        zbus::Proxy::new(&bus, owner.as_str(), device.as_str(), "org.bluez.Device1").await?;
    let path = zbus::zvariant::ObjectPath::try_from(PATH)?;
    manager
        .call::<_, _, ()>("RegisterAgent", &(&path, "KeyboardDisplay"))
        .await?;
    let result = if prompts.is_closed() {
        Ok(())
    } else {
        futures_lite::future::or(remote.call::<_, _, ()>("Pair", &()), async {
            prompts.closed().await;
            remote.call_noreply("CancelPairing", &()).await
        })
        .await
    };
    let _ = manager.call_noreply("UnregisterAgent", &(path,)).await;
    result
}

impl Agent {
    fn check(&self, header: &Header<'_>, device: Option<&OwnedObjectPath>) -> Result<(), Error> {
        if header
            .sender()
            .is_none_or(|name| name.as_str() != self.owner.as_str())
            || device.is_some_and(|path| path != &self.device)
        {
            return Err(Error::Rejected("Unexpected pairing request".into()));
        }
        Ok(())
    }

    async fn ask(&self, message: String, input: Option<Input>) -> Result<String, Error> {
        let (answer, response) = async_channel::bounded(1);
        self.show(Prompt {
            message,
            input,
            answer: Some(answer),
        })?;
        response
            .recv()
            .await
            .map_err(|_| Error::Rejected("Pairing declined".into()))
    }

    fn show(&self, prompt: Prompt) -> Result<(), Error> {
        self.prompts
            .try_send(Some(prompt))
            .map_err(|_| Error::Canceled("Pairing page closed".into()))
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn request_confirmation(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        self.check(&header, Some(&device))?;
        self.ask(
            format!("Does {passkey:06} match the code on the device?"),
            None,
        )
        .await?;
        Ok(())
    }

    async fn request_authorization(
        &self,
        device: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        self.check(&header, Some(&device))?;
        self.ask("Allow pairing with this device?".into(), None)
            .await?;
        Ok(())
    }

    #[zbus(name = "RequestPinCode")]
    async fn request_pin_code(
        &self,
        device: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, Error> {
        self.check(&header, Some(&device))?;
        self.ask(
            "Enter the device PIN (up to 16 bytes)".into(),
            Some(Input::Pin),
        )
        .await
    }

    async fn request_passkey(
        &self,
        device: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<u32, Error> {
        self.check(&header, Some(&device))?;
        self.ask(
            "Enter the device passkey (up to six digits)".into(),
            Some(Input::Passkey),
        )
        .await?
        .parse()
        .map_err(|_| Error::Rejected("Invalid passkey".into()))
    }

    async fn display_passkey(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
        entered: u16,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        self.check(&header, Some(&device))?;
        self.show(Prompt {
            message: format!("Type {passkey:06} on the device ({entered} digits entered)"),
            input: None,
            answer: None,
        })
    }

    #[zbus(name = "DisplayPinCode")]
    async fn display_pin_code(
        &self,
        device: OwnedObjectPath,
        pincode: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        self.check(&header, Some(&device))?;
        self.show(Prompt {
            message: format!("Type {pincode} on the device"),
            input: None,
            answer: None,
        })
    }

    async fn authorize_service(
        &self,
        device: OwnedObjectPath,
        uuid: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        self.check(&header, Some(&device))?;
        self.ask(format!("Allow the device to use service {uuid}?"), None)
            .await?;
        Ok(())
    }

    async fn cancel(&self, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        self.check(&header, None)?;
        let _ = self.prompts.try_send(None);
        Ok(())
    }

    async fn release(&self, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        self.cancel(header).await
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    #[test]
    fn test_services_bluetooth_agent_input_accepts_valid_codes() -> Result<()> {
        // -- Setup & Fixtures
        let passkey = Input::Passkey;
        let pin = Input::Pin;

        // -- Exec & Check
        for value in ["0", "000007", "999999"] {
            assert!(passkey.accepts(value));
        }
        for value in ["", "0000000", "1a", "-1", " 1"] {
            assert!(!passkey.accepts(value));
        }
        assert!(pin.accepts("abc123"));
        assert!(!pin.accepts(""));
        assert!(!pin.accepts("12345678901234567"));
        assert!(!pin.accepts("abc\n"));
        Ok(())
    }
}

// endregion: --- Tests
