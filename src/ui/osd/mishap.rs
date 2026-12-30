//! The failures a person can cause, and the sentence the OSD pill shows for
//! each.
//!
//! A failure reaches the person as a plain sentence (HIG 7.4). The raw error
//! text, such as a socket path or `os error 2`, goes to Diagnostics and the
//! log through `Osd::fail`, never to the pill.

use crate::domain::{Action, WindowId, WorkspaceId};

/// The sentence for a failure this table has no entry for.
const GENERIC_SENTENCE: &str = "Something went wrong";

/// Something the person tried that the shell could not do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::ui) enum Mishap {
    Volume,
    SoundDevices,
    WifiNetworks,
    ConnectWifi,
    Brightness,
    Launch {
        name: String,
    },
    OpenSearchResult {
        name: String,
    },
    Media,
    TrayItem,
    NotificationAction,
    Screenshot,
    ScreenshotClipboard,
    ScreenRecording,
    KeepAwake,
    LockSession,
    LogOut,
    Suspend,
    Restart,
    ShutDown,

    /// Night Light did not turn on, or off when `on` is false.
    NightLight {
        on: bool,
    },

    /// Night Light cannot run in this session.
    NightLightUnavailable,

    /// The folder chooser could not ask for a folder, so its sentence names
    /// the way that is left: the path field beside Browse.
    ChooseFolder,
    Settings,
    DockFavorites,
    KeyboardLayout,
    MoveWindow,
    Workspace(WorkspaceId),
    Window(WindowId),
    Open(Surface),

    /// A failure with no entry of its own. It shows the generic sentence.
    Other,
}

/// A surface the shell could not open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui) enum Surface {
    Launcher,
    Overview,
    ClipboardHistory,
    SystemMenu,
    AuthPrompt,
}

impl Mishap {
    /// The one line the pill shows, in plain words and without a colon.
    pub(in crate::ui) fn sentence(&self) -> String {
        let sentence = match self {
            Self::Volume => "Couldn't change the volume",
            Self::SoundDevices => "Couldn't change the sound device or microphone",
            Self::WifiNetworks => "Couldn't refresh Wi-Fi networks",
            Self::ConnectWifi => "Couldn't connect to the Wi-Fi network",
            Self::Brightness => "Couldn't change the brightness",
            Self::Launch { name } | Self::OpenSearchResult { name } => {
                return format!("Couldn't open {name}");
            }
            Self::Media => "Couldn't control playback",
            Self::TrayItem => "The tray item didn't respond",
            Self::NotificationAction => "Couldn't send the notification action",
            Self::Screenshot => "Couldn't take a screenshot",
            Self::ScreenshotClipboard => "Couldn't copy the screenshot",
            Self::ScreenRecording => "Couldn't save a screen recording",
            Self::KeepAwake => "Couldn't turn on Keep Awake",
            Self::LockSession => "Couldn't lock the session",
            Self::LogOut => "Couldn't log out",
            Self::Suspend => "Couldn't suspend the system",
            Self::Restart => "Couldn't restart the system",
            Self::ShutDown => "Couldn't shut down the system",
            Self::NightLight { on: true } => "Couldn't turn on Night Light",
            Self::NightLight { on: false } => "Couldn't turn off Night Light",
            Self::NightLightUnavailable => {
                "Night Light needs Gammastep installed as a systemd user service"
            }
            Self::ChooseFolder => "Couldn't open the folder chooser, so type the path instead",
            Self::Settings => "Couldn't apply the settings",
            Self::DockFavorites => "Couldn't save the dock favorites",
            Self::KeyboardLayout => "Couldn't switch the keyboard layout",
            Self::MoveWindow => "Couldn't move the window",
            Self::Workspace(id) => return format!("Couldn't switch to workspace {id}"),
            Self::Window(_) => "Couldn't switch to that window",
            Self::Open(Surface::Launcher) => "Couldn't open the launcher",
            Self::Open(Surface::Overview) => "Couldn't open Overview",
            Self::Open(Surface::ClipboardHistory) => "Couldn't open clipboard history",
            Self::Open(Surface::AuthPrompt) => "Couldn't open the authentication prompt",
            Self::Open(Surface::SystemMenu) => "Couldn't open the system menu",
            Self::Other => GENERIC_SENTENCE,
        };
        sentence.to_owned()
    }

    /// The action Diagnostics lists the raw error under.
    pub(in crate::ui) fn action(&self) -> String {
        let action = match self {
            Self::Volume => "Read or adjust volume",
            Self::SoundDevices => "Change sound device or microphone",
            Self::WifiNetworks => "Refresh Wi-Fi networks",
            Self::ConnectWifi => "Connect to Wi-Fi",
            Self::Brightness => "Adjust screen brightness",
            Self::Launch { .. } => "Launch application",
            Self::OpenSearchResult { .. } => "Open search result",
            Self::Media => "Control media playback",
            Self::TrayItem => "Activate system tray item",
            Self::NotificationAction => "Send notification action",
            Self::Screenshot => "Take a screenshot",
            Self::ScreenshotClipboard => "Copy the screenshot",
            Self::ScreenRecording => "Record the screen",
            Self::KeepAwake => "Keep Awake",
            Self::LockSession => "Lock the session",
            Self::LogOut => "Log out",
            Self::Suspend => "Suspend the system",
            Self::Restart => "Restart the system",
            Self::ShutDown => "Shut down the system",
            Self::NightLight { on: true } => "Turn on Night Light",
            Self::NightLight { on: false } => "Turn off Night Light",
            Self::NightLightUnavailable => "Read Night Light status",
            Self::ChooseFolder => "Choose a folder",
            Self::Settings => "Apply shell settings",
            Self::DockFavorites => "Save dock favorites",
            Self::KeyboardLayout => "Switch keyboard layout",
            Self::MoveWindow => "Move window to workspace",
            Self::Workspace(id) => return format!("Focus workspace {id}"),
            Self::Window(id) => return format!("Activate window {}", id.as_str()),
            Self::Open(Surface::Launcher) => "Open the launcher",
            Self::Open(Surface::Overview) => "Open Overview",
            Self::Open(Surface::ClipboardHistory) => "Open clipboard history",
            Self::Open(Surface::AuthPrompt) => "Open authentication prompt",
            Self::Open(Surface::SystemMenu) => "Open the system menu",
            Self::Other => "Shell action",
        };
        action.to_owned()
    }
}

/// A compositor action that failed, or `None` when the coordinator cannot say
/// which one did.
impl From<Option<&Action>> for Mishap {
    fn from(action: Option<&Action>) -> Self {
        match action {
            Some(Action::FocusWorkspace(id)) => Self::Workspace(*id),
            Some(Action::ActivateWindow(id)) | Some(Action::ToggleShrinkable(id)) => {
                Self::Window(id.clone())
            }
            None => Self::Other,
        }
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    use super::*;

    /// One of every mishap.
    fn every_mishap() -> Vec<Mishap> {
        vec![
            Mishap::Volume,
            Mishap::Brightness,
            Mishap::Launch {
                name: "Files".to_owned(),
            },
            Mishap::Media,
            Mishap::TrayItem,
            Mishap::KeepAwake,
            Mishap::LockSession,
            Mishap::LogOut,
            Mishap::NightLight { on: true },
            Mishap::NightLight { on: false },
            Mishap::NightLightUnavailable,
            Mishap::ChooseFolder,
            Mishap::Settings,
            Mishap::DockFavorites,
            Mishap::KeyboardLayout,
            Mishap::MoveWindow,
            Mishap::Workspace(WorkspaceId::new(3)),
            Mishap::Window(WindowId::new("0x1".to_owned())),
            Mishap::Open(Surface::Launcher),
            Mishap::Open(Surface::Overview),
            Mishap::Open(Surface::ClipboardHistory),
            Mishap::Open(Surface::SystemMenu),
            Mishap::Other,
        ]
    }

    #[test]
    fn test_ui_osd_mishap_sentence_is_one_plain_line_without_a_colon() -> Result<()> {
        // -- Exec & Check
        for mishap in every_mishap() {
            let sentence = mishap.sentence();
            assert!(!sentence.is_empty(), "{mishap:?}");
            assert!(!sentence.contains([':', '\n']), "{sentence}");
            assert!(!sentence.to_lowercase().contains("error"), "{sentence}");
            assert!(
                sentence.starts_with(|first: char| first.is_uppercase()),
                "{sentence}"
            );
        }

        Ok(())
    }

    #[test]
    fn test_ui_osd_mishap_sentence_names_the_app_and_the_workspace() -> Result<()> {
        // -- Exec & Check
        let launch = Mishap::Launch {
            name: "Files".to_owned(),
        };
        assert_eq!(launch.sentence(), "Couldn't open Files");
        assert_eq!(
            Mishap::Workspace(WorkspaceId::new(3)).sentence(),
            "Couldn't switch to workspace 3"
        );

        Ok(())
    }

    #[test]
    fn test_ui_osd_mishap_from_unknown_action_shows_the_generic_sentence() -> Result<()> {
        // -- Exec
        let mishap = Mishap::from(None);

        // -- Check
        assert_eq!(mishap, Mishap::Other);
        assert_eq!(mishap.sentence(), GENERIC_SENTENCE);

        Ok(())
    }

    #[test]
    fn test_ui_osd_mishap_from_action_keeps_the_diagnostics_label() -> Result<()> {
        // -- Setup & Fixtures
        let focus = Action::FocusWorkspace(WorkspaceId::new(2));
        let activate = Action::ActivateWindow(WindowId::new("0x1".to_owned()));

        // -- Exec & Check
        assert_eq!(
            Mishap::from(Some(&focus)),
            Mishap::Workspace(WorkspaceId::new(2))
        );
        assert_eq!(Mishap::from(Some(&focus)).action(), "Focus workspace 2");
        assert_eq!(
            Mishap::from(Some(&activate)).action(),
            "Activate window 0x1"
        );

        Ok(())
    }
}

// endregion: --- Tests
