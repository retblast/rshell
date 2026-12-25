//! The rshell application root.
//!
//! `ShellApp` owns the confirmed compositor state, the Hyprland session
//! runtime, and the layer-shell bar surface. A normal launch opens one bar
//! surface on the preferred output. The ordinary window stays available as a
//! smoke path so the shell can be checked without a compositor.
//!
//! The state rules are strict:
//!
//! - The session runtime owns every socket. It runs on its own threads.
//! - `Coordinator` owns the confirmed state. Only compositor evidence changes
//!   the selected workspace or the focused window.
//! - A click sends a typed intent. The selection moves when the compositor
//!   confirms it.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::PoisonError;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, Bounds, Context, DisplayId, Entity, IntoElement, PlatformDisplay, Render,
    Subscription, Task, Window, WindowBackgroundAppearance, div, prelude::*, px,
};
use log::{error, warn};
use uuid::Uuid;

use crate::application::Coordinator;
use crate::capture::CaptureController;
use crate::domain::SessionGeneration;
use crate::services::output_router::OutputRouter;
use crate::services::overview_state::OverviewConfirmedState;
use crate::services::session::Session;
use crate::services::state_sync::{ConnectionStatus, SessionAvailability};
use crate::theme::{Tokens, materials};
use crate::ui::background::BackgroundSurface;
use crate::ui::clipboard::ClipboardHistoryView;
use crate::ui::launcher::LauncherView;
use crate::ui::osd::Mishap;
use crate::ui::overview::OverviewPanel;
use crate::ui::settings::SettingsPanel;
use crate::ui::shell::{DeferredWindowRequest, backdrop};
use crate::ui::{bar, dock, osd, system_menu, tooltip, workspace_drag};

/// Namespace of the bar's layer-shell surface.
pub(in crate::ui) const BAR_NAMESPACE: &str = "rshell-bar";

/// The layer-shell namespace of the launcher.
pub(in crate::ui) const LAUNCHER_NAMESPACE: &str = "rshell-launcher";

/// The layer-shell namespace of the standalone clipboard history.
pub(in crate::ui) const CLIPBOARD_NAMESPACE: &str = "rshell-clipboard";

/// The layer-shell namespace of the overview.
pub(in crate::ui) const OVERVIEW_NAMESPACE: &str = "rshell-overview";

/// The layer-shell namespace of the unified authentication prompt.
pub(in crate::ui) const AUTH_PROMPT_NAMESPACE: &str = "rshell-auth-prompt";

/// Environment variable that names the preferred Hyprland output.
const OUTPUT_ENV: &str = "RSHELL_OUTPUT";

/// How long the shell waits for the compositor before it opens the bar
/// without compositor information.
const BAR_OPEN_FALLBACK_MS: u64 = 750;

/// The output, display, and logical width that identify one bar surface.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct BarTarget {
    pub(in crate::ui) monitor_name: Option<String>,
    pub(in crate::ui) display_id: DisplayId,
    pub(in crate::ui) logical_width: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) struct WallpaperOutput {
    pub(super) display_id: DisplayId,
    pub(super) bounds: Bounds<gpui::Pixels>,
}

/// The rshell application root.
pub struct ShellApp {
    pub(in crate::ui) tokens: Tokens,
    pub(super) _appearance_subscription: Option<gpui::Task<()>>,
    pub(in crate::ui) coordinator: Coordinator,
    pub(in crate::ui) session: Session,
    pub(in crate::ui) output_colors: crate::services::rcomp_color::OutputColors,
    pub(in crate::ui) color_pending: bool,
    pub(in crate::ui) color_error: Option<crate::Failure>,
    pub(in crate::ui) status: ConnectionStatus,
    pub(in crate::ui) availability: SessionAvailability,
    pub(in crate::ui) generation: SessionGeneration,
    pub(in crate::ui) clock: chrono::DateTime<chrono::Local>,
    pub(in crate::ui) overview: OverviewConfirmedState,
    pub(in crate::ui) capture_controller: Option<CaptureController>,
    pub(in crate::ui) overview_panel: Option<AnyWindowHandle>,
    pub(in crate::ui) overview_panel_entity: Option<Entity<OverviewPanel>>,
    pub(in crate::ui) overview_window_request: Option<DeferredWindowRequest>,
    pub(in crate::ui) settings_entity: Option<Entity<SettingsPanel>>,
    pub(in crate::ui) popup_backdrops:
        HashMap<AnyWindowHandle, crate::services::popup_backdrop::PopupBackdrop>,

    /// The popup whose page has a folder chooser open. Its click target
    /// lets presses through until the chooser is gone.
    pub(in crate::ui) chooser_host: Option<AnyWindowHandle>,

    /// The display the shell's own Wayland surfaces connect to. An offline
    /// shell has none, so a scenario test never reaches the display it runs in.
    pub(in crate::ui) display_socket: Option<crate::services::display_socket::DisplaySocket>,
    pub(in crate::ui) material_manager: bool,
    pub(in crate::ui) system_menu_window: Option<AnyWindowHandle>,
    pub(in crate::ui) system_menu_entry: Option<system_menu::MenuEntry>,
    pub(in crate::ui) system_menu_request: Option<DeferredWindowRequest>,
    pub(in crate::ui) system_scroll: system_menu::SystemScroll,

    /// The optional Wayland clipboard selection worker.
    pub(in crate::ui) clipboard_worker: Option<crate::services::clipboard_worker::ClipboardWorker>,

    /// Bounded clipboard entries kept only in memory.
    pub(in crate::ui) clipboard_history: crate::services::clipboard_history::ClipboardHistory,

    /// Current clipboard service status.
    pub(in crate::ui) clipboard_status: crate::services::clipboard_history::ClipboardStatus,

    /// Whether a worker clear is waiting for its ordered acknowledgement.
    pub(in crate::ui) clipboard_clear_pending: bool,

    /// The clipboard history window, when it is open.
    pub(in crate::ui) clipboard_window: Option<AnyWindowHandle>,
    pub(in crate::ui) clipboard_entity: Option<Entity<ClipboardHistoryView>>,

    /// The pending clipboard history window request, if any.
    pub(in crate::ui) clipboard_window_request: Option<DeferredWindowRequest>,

    /// FIFO queue for Polkit and SSH askpass prompts (owned on the GPUI thread).
    pub(in crate::ui) auth_queue: crate::services::auth_prompt::AuthPromptQueue,

    /// Active handle for the background Polkit authentication agent worker.
    pub(in crate::ui) polkit_agent: Option<crate::services::polkit_agent::PolkitAgentHandle>,

    /// The unified authentication prompt window, when it is open.
    pub(in crate::ui) auth_prompt_window: Option<AnyWindowHandle>,

    /// The pending authentication prompt window request, if any.
    pub(in crate::ui) auth_prompt_window_request: Option<DeferredWindowRequest>,
    pub(in crate::ui) wallpaper_runtime: crate::services::wallpaper_runtime::WallpaperRuntime,

    /// The latest user wallpaper request. Save results use its generation to
    /// avoid clearing the status of a newer request.
    pub(in crate::ui) wallpaper_user_apply_generation: Option<u64>,
    pub(in crate::ui) brightness_level: Option<u8>,

    /// The brightness a slider last asked for. The worker takes relative
    /// steps, so the next slider request is measured from this until a
    /// relative action clears it, and steps in flight add up to the asked
    /// value instead of overshooting it.
    pub(in crate::ui) brightness_request: Option<u8>,
    pub(in crate::ui) display_brightness: std::collections::BTreeMap<
        String,
        crate::Result<crate::services::display_brightness::Reading>,
    >,

    pub(in crate::ui) keyboard_layout: Option<String>,
    pub(in crate::ui) keyboard_switch_pending: bool,
    pub(in crate::ui) device_state: crate::services::device_state::DeviceServiceState,
    pub(in crate::ui) network_status: crate::services::network::NetworkStatus,
    pub(in crate::ui) weather: Option<crate::services::weather::Reading>,
    pub(in crate::ui) sensors: Entity<crate::services::sensors::Sample>,
    pub(in crate::ui) lock_keys: [bool; 2],
    pub(in crate::ui) keep_awake: Option<zbus::zvariant::OwnedFd>,
    pub(in crate::ui) keep_awake_pending: bool,
    pub(in crate::ui) volume_worker: Option<crate::services::volume_worker::VolumeWorker>,

    /// The volume a slider last asked for.
    pub(in crate::ui) volume_request: Option<u8>,

    /// The OSD notice and the pill that shows it under the bar.
    pub(in crate::ui) osd: osd::Osd,
    pub(in crate::ui) backlight_worker: Option<crate::services::backlight_worker::BacklightWorker>,
    pub(in crate::ui) battery_worker: Option<crate::services::battery_worker::BatteryWorker>,
    pub(in crate::ui) media_worker: Option<crate::services::mpris_worker::MediaWorker>,
    pub(in crate::ui) tray_menu: Option<system_menu::TrayMenu>,
    pub(in crate::ui) tray_menu_request: u64,
    pub(in crate::ui) tray_images: std::collections::BTreeMap<
        crate::services::tray_dock_state::TrayItemIdentity,
        std::sync::Arc<gpui::RenderImage>,
    >,
    pub(in crate::ui) tray_worker: Option<crate::services::tray_worker::TrayWorker>,

    /// Runtime status of the StatusNotifierWatcher registration.
    pub(in crate::ui) tray_status: crate::services::diagnostics::RuntimeStatus,
    pub(in crate::ui) tray_dock: crate::services::tray_dock_state::TrayDockState,

    /// The desktop entries that the shell can launch.
    pub(in crate::ui) app_catalog: crate::services::app_launcher::AppCatalog,

    /// Whether the launcher worker has published its desktop-entry catalog.
    pub(in crate::ui) launcher_catalog_loaded: bool,

    /// The serialized launcher worker. It owns the catalog and starts apps.
    pub(in crate::ui) launcher_worker: Option<crate::services::app_launcher::LauncherWorker>,
    pub(in crate::ui) next_launch_id: u64,
    pub(in crate::ui) pending_picker_launch: Option<u64>,

    /// The launcher window, when it is open.
    pub(in crate::ui) launcher_window: Option<AnyWindowHandle>,
    pub(in crate::ui) launcher_entity: Option<Entity<LauncherView>>,

    /// The pending launcher window request, if any.
    pub(in crate::ui) launcher_window_request: Option<DeferredWindowRequest>,

    /// The running applications, grouped for the dock.
    pub(in crate::ui) dock_apps: Vec<crate::services::dock::DockApp>,
    pub(super) active_workspace_floating: bool,
    pub(in crate::ui) dock_window: Option<AnyWindowHandle>,
    pub(in crate::ui) dock_request: Option<DeferredWindowRequest>,
    pub(in crate::ui) dock_target: Option<(DisplayId, u32, dock::Surface, bool)>,
    pub(in crate::ui) dock_reveal: dock::EdgeReveal,

    /// The accepted shell configuration. It owns the appearance preferences and
    /// the bar layout choices.
    pub(in crate::ui) shell_config: crate::services::shell_config::ShellConfig,

    /// The runtime that persists configuration updates off the UI thread.
    pub(in crate::ui) shell_config_runtime: crate::services::shell_config::ShellConfigRuntime,
    pub(in crate::ui) keyboard_name: Option<String>,
    pub(in crate::ui) last_notification_revision: u64,
    pub(in crate::ui) notification_dnd: bool,
    pub(in crate::ui) notification_toast: meniscus_ui::toast::ToastPresenter,
    pub(in crate::ui) notification_toast_notice: Option<crate::domain::Notification>,
    pub(in crate::ui) toast_window: Option<AnyWindowHandle>,
    pub(in crate::ui) toast_request: Option<DeferredWindowRequest>,
    pub(in crate::ui) notification_commands:
        Option<std::sync::mpsc::Sender<crate::services::dbus_notification::NotificationCommand>>,
    pub(in crate::ui) notification_server_thread: Option<std::thread::JoinHandle<()>>,

    /// Runtime status of the notification service.
    pub(in crate::ui) notification_status:
        std::sync::Arc<std::sync::Mutex<crate::services::diagnostics::RuntimeStatus>>,

    /// The last volume service error.
    pub(in crate::ui) volume_error: Option<crate::Failure>,

    /// Whether the battery service confirmed that no battery is available.
    pub(in crate::ui) battery_unavailable: bool,

    /// Bounded history of failed user actions.
    pub(in crate::ui) failure_history: crate::services::diagnostics::FailureHistory,
    pub(in crate::ui) notification_coordinator: std::sync::Arc<
        std::sync::Mutex<crate::services::notification_state::NotificationCoordinator>,
    >,

    /// Capture instance counter, incremented on every capture start or
    /// retarget. The poller captures this value at spawn time and rejects
    /// frames and statuses from replaced workers.
    pub(in crate::ui) capture_instance: u64,
    pub(in crate::ui) screenshot_job: Option<crate::ui::system_menu::CaptureJob>,
    pub(in crate::ui) bar_window: Option<AnyWindowHandle>,
    pub(in crate::ui) bar_light: materials::SurfaceLight,
    pub(in crate::ui) bar_refraction: crate::ui::emerge::RefractionPaint,

    /// The bar window that is cleared and input-transparent while the
    /// see-through workspace drag pane covers it.
    pub(in crate::ui) drag_hidden_bar: Option<AnyWindowHandle>,

    /// The one tooltip, of a control of the bar or the dock.
    pub(in crate::ui) tooltips: tooltip::Tooltips,
    pub(in crate::ui) workspace_drag: workspace_drag::WorkspaceDrag,
    pub(in crate::ui) drag_elasticity: u8,
    pub(in crate::ui) bar_target: Option<BarTarget>,

    /// Background wallpaper surfaces, keyed by output name.
    pub(in crate::ui) background_surfaces: std::collections::BTreeMap<
        String,
        (AnyWindowHandle, Entity<BackgroundSurface>, WallpaperOutput),
    >,

    /// The currently displayed wallpaper image.
    pub(in crate::ui) background_image:
        Option<crate::services::wallpaper_runtime::DecodedWallpaper>,

    /// What is behind each shell surface, for the contrast rule.
    pub(in crate::ui) backdrops: backdrop::Backdrops,
    pub(in crate::ui) wallpaper_border_queued: bool,
    pub(in crate::ui) bar_open_pending: bool,
    pub(in crate::ui) output_router: OutputRouter,
    pub(in crate::ui) monitor_refresh_in_flight: bool,
    pub(in crate::ui) monitor_refresh_needed: bool,

    /// Poll numbered slots while Gaming is open on any output.
    pub(super) gaming_monitor_poll: Option<Task<()>>,
    pub(in crate::ui) preferred_output: Option<String>,

    /// Whether this state runs without compositor-backed runtime surfaces.
    pub(in crate::ui) offline_mode: bool,
    pub(in crate::ui) _display_subscription: Option<Subscription>,
}

pub(in crate::ui) struct StartupSettings {
    shell: crate::services::shell_config::ShellConfig,
    wallpaper: crate::services::wallpaper::WallpaperSettings,
    clock: chrono::DateTime<chrono::Local>,

    /// The token set with the `tokens.toml` overrides, or the built-in set
    /// when the file cannot be used.
    meniscus: crate::theme::Meniscus,

    /// Why `tokens.toml` cannot be used.
    manifest_error: Option<meniscus_core::theme::manifest::Error>,
}

impl StartupSettings {
    pub(in crate::ui) fn load() -> Self {
        let (meniscus, manifest_error) = match crate::services::shell_config::load_tokens() {
            Ok(meniscus) => (meniscus, None),
            Err(error) => (Default::default(), Some(error)),
        };
        Self {
            shell: crate::services::shell_config::load(),
            wallpaper: crate::services::wallpaper::load_settings(),
            clock: chrono::Local::now(),
            meniscus,
            manifest_error,
        }
    }
}

/// The background runtimes that the shell cannot run without.
///
/// They start before the shell entity, so a failure stops startup the way a
/// failed [`Session::start`] does.
pub(in crate::ui) struct StartupRuntimes {
    shell_config: crate::services::shell_config::ShellConfigRuntime,
    wallpaper: crate::services::wallpaper_runtime::WallpaperRuntime,
}

impl StartupRuntimes {
    /// Start the runtimes with the saved settings. Fails when the OS refuses a
    /// worker thread.
    pub(in crate::ui) fn start(settings: &StartupSettings) -> crate::Result<Self> {
        Ok(Self {
            shell_config: crate::services::shell_config::ShellConfigRuntime::new(
                settings.shell.clone(),
            )?,
            wallpaper: crate::services::wallpaper_runtime::WallpaperRuntime::new(
                settings.wallpaper.clone(),
            )?,
        })
    }

    /// Start the runtimes with default settings for an offline scenario. The
    /// shell configuration runtime saves to `config_path`. Fails when the OS
    /// refuses a worker thread.
    #[cfg(test)]
    pub(in crate::ui) fn start_for_test(
        config_path: impl Into<std::path::PathBuf>,
    ) -> crate::Result<Self> {
        Ok(Self {
            shell_config: crate::services::shell_config::ShellConfigRuntime::from_path(
                crate::services::shell_config::ShellConfig::default(),
                config_path,
            )?,
            wallpaper: crate::services::wallpaper_runtime::WallpaperRuntime::new(
                Default::default(),
            )?,
        })
    }
}

impl ShellApp {
    /// Build the application state on a started session and start the
    /// background runtime.
    #[expect(clippy::disallowed_methods, reason = "legacy: lane 14")]
    pub(in crate::ui) fn new(
        cx: &mut Context<Self>,
        mut startup: StartupSettings,
        session: Session,
        runtimes: StartupRuntimes,
        display: crate::services::display_socket::DisplayEnvironment,
    ) -> Self {
        let manifest_error = startup.manifest_error.take();
        let shell_config = &startup.shell;
        let mut tokens = Tokens::new(startup.meniscus, shell_config.appearance.to_preferences());
        if display.capabilities.supports_blur() {
            tokens.set_compositor_blur(crate::theme::BlurCapability::Supported);
        }
        let updates = session.receiver();

        Self::observe_popup_closes(cx);

        // The runtime sends typed updates. The view applies them on the GPUI
        // thread and ignores anything from an obsolete session.
        cx.spawn(async move |weak, cx| {
            while let Ok(update) = updates.recv().await {
                if weak
                    .update(cx, |shell, cx| shell.handle_update(update, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // The workspace toggle also works on empty workspaces, where Hyprland
        // emits no changefloatingmode event.
        if !session.is_rcomp()
            && let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        {
            let mode_dir = std::path::PathBuf::from(runtime).join("hypr-float-ws");
            cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let Ok((generation, workspace)) = weak.update(cx, |shell, _| {
                        let workspace = shell.state().active_workspace().filter(|_| {
                            shell.shell_config.shell.show_dock
                                && shell.availability.command_session().is_some()
                        });
                        (shell.generation, workspace)
                    }) else {
                        break;
                    };
                    let enabled = if let Some(workspace) = workspace {
                        let path = mode_dir.join(workspace.value().to_string());
                        cx.background_executor()
                            .spawn(async move { path.is_file() })
                            .await
                    } else {
                        false
                    };
                    if weak
                        .update(cx, |shell, cx| {
                            if shell.generation == generation
                                && (workspace.is_none()
                                    || shell.state().active_workspace() == workspace)
                            {
                                shell.sync_dock(enabled, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        // Sample local time off-thread. Timezone lookup can touch the filesystem.
        let mut clock = startup.clock;
        cx.spawn(async move |weak, cx| {
            loop {
                clock = bar::sample_next_minute(clock, cx.background_executor()).await;
                if weak
                    .update(cx, |shell, cx| {
                        shell.clock = clock;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // The shell state does not exist yet, so a failed start is recorded
        // once it does.
        let sensors_failure = match crate::services::sensors::watch() {
            Ok(sensor_updates) => {
                cx.spawn(async move |weak, cx| {
                    while let Ok(sample) = sensor_updates.recv().await {
                        if weak
                            .update(cx, |shell, cx| {
                                // Only windows that read sensors need a frame.
                                shell.sensors.update(cx, |current, cx| {
                                    if *current != sample {
                                        *current = sample;
                                        cx.notify();
                                    }
                                });
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                None
            }
            Err(error) => Some(error),
        };

        cx.spawn(async move |weak, cx| {
            let mut next_weather = None;
            loop {
                let Ok((show_weather, show_lock_keys)) = weak.update(cx, |shell, _| {
                    (
                        shell.shell_config.shell.show_weather,
                        shell.shell_config.shell.show_lock_keys,
                    )
                }) else {
                    break;
                };
                let now = std::time::Instant::now();
                let fetch_weather = show_weather && next_weather.is_none_or(|next| now >= next);
                let executor = cx.background_executor().clone();
                if fetch_weather {
                    next_weather = Some(now + Duration::from_secs(15 * 60));
                    let entity = weak.clone();
                    let fetch = executor.spawn(async { crate::services::weather::fetch() });
                    cx.spawn(async move |cx| {
                        let weather = fetch.await;
                        let _ = entity.update(cx, |shell, cx| {
                            if shell.shell_config.shell.show_weather && shell.weather != weather {
                                shell.weather = weather;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                } else if !show_weather {
                    next_weather = None;
                }
                if show_lock_keys {
                    let active = executor
                        .spawn(async { crate::services::lock_keys::active() })
                        .await;
                    let _ = weak.update(cx, |shell, cx| {
                        if shell.lock_keys != active {
                            shell.lock_keys = active;
                            cx.notify();
                        }
                    });
                }
                executor.timer(Duration::from_secs(1)).await;
            }
        })
        .detach();

        // The bar opens as soon as the compositor reports its outputs, because
        // the snapshot also carries the output scale. A session without a
        // compositor still opens the bar after this delay.
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(BAR_OPEN_FALLBACK_MS))
                .await;
            let _ = weak.update(cx, |shell, cx| {
                if shell.bar_window.is_none() {
                    shell.sync_bar_output(cx);
                }
            });
        })
        .detach();

        cx.on_app_quit(|shell, cx| {
            if let Some(sender) = shell.notification_commands.take() {
                let _ =
                    sender.send(crate::services::dbus_notification::NotificationCommand::Shutdown);
            }
            let worker = shell.notification_server_thread.take();
            let executor = cx.background_executor().clone();
            let border_cleanup = shell
                .availability
                .command_session()
                .filter(|_| shell.wallpaper_border_queued)
                .map(|session| shell.session.clear_wallpaper_border(session));
            async move {
                if let Some(cleanup) = border_cleanup {
                    cleanup.await;
                }
                if let Some(worker) = worker {
                    executor
                        .spawn(async move {
                            if worker.join().is_err() {
                                error!("notification worker panicked");
                            }
                        })
                        .await;
                }
            }
        })
        .detach();

        // Keep saves in order and keep service polling live during disk I/O.
        let (wallpaper_saves, save_requests) =
            async_channel::unbounded::<(u64, crate::services::wallpaper::WallpaperSettings)>();
        let (saved, save_results) = async_channel::unbounded();
        let mut save_worker = Some(cx.background_executor().spawn(async move {
            while let Ok((generation, settings)) = save_requests.recv().await {
                let result = crate::services::wallpaper::save_settings(&settings);
                let _ = saved.try_send((generation, result));
            }
        }));
        let save_shutdown = wallpaper_saves.clone();
        cx.on_app_quit(move |_, _| {
            save_shutdown.close();
            let worker = save_worker.take();
            async move {
                if let Some(worker) = worker {
                    worker.await;
                }
            }
        })
        .detach();

        cx.spawn(async move |weak, cx| {
            while let Ok((generation, result)) = save_results.recv().await {
                if weak
                    .update(cx, |shell, cx| {
                        if let Err(error) = &result {
                            shell
                                .failure_history
                                .record("Persist wallpaper settings", error);
                        }
                        if shell.wallpaper_user_apply_generation == Some(generation)
                            && let Some(entity) = &shell.settings_entity
                        {
                            let message = match result {
                                Ok(()) => "Applied wallpaper".to_owned(),
                                Err(error) => format!("Applied but persist failed: {error}"),
                            };
                            entity.update(cx, |panel, cx| {
                                panel.pending = false;
                                panel.status = Some(message);
                                cx.notify();
                            });
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |weak, cx| {
            // Startup: start notification D-Bus server on a private thread.
            let _ = weak.update(cx, |shell, _cx| {
                let coord = shell.notification_coordinator.clone();
                let status = shell.notification_status.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let spawned = std::thread::Builder::new()
                    .name(crate::services::thread_name::NOTIFICATIONS.into())
                    .spawn(move || {
                        match crate::services::dbus_notification::NotificationServer::from_coordinator(
                            coord,
                        ) {
                            Ok(server) => {
                                let scheduled = server.run_scheduler(rx, |claim| {
                                    *status.lock().unwrap_or_else(PoisonError::into_inner) =
                                        claim.into();
                                });
                                if let Err(error) = scheduled {
                                    error!("notification scheduler failed: {error}");
                                }
                            }
                            Err(e) => {
                                let e = crate::Error::from(e);
                                *status.lock().unwrap_or_else(PoisonError::into_inner) =
                                    crate::services::diagnostics::RuntimeStatus::Unavailable((&e).into());
                                error!("notification server failed: {e}");
                            }
                        }
                    });
                if let Some(handle) = shell.failure_history.record_start(
                    crate::services::diagnostics::Worker::Notifications,
                    spawned.map_err(crate::Error::from),
                ) {
                    shell.notification_commands = Some(tx);
                    shell.notification_server_thread = Some(handle);
                }
            });

            // Startup: spawn tray worker.
            let _ = weak.update(cx, |shell, _cx| {
                let started = crate::services::tray_worker::TrayWorker::spawn();
                shell.tray_worker = shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Tray, started);
            });

            // Startup: spawn the launcher worker. It discovers the desktop
            // entries on its own thread and publishes the catalog.
            let _ = weak.update(cx, |shell, _cx| {
                let started = crate::services::app_launcher::LauncherWorker::spawn();
                shell.launcher_worker = shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Launcher, started);
            });

            // Startup: spawn the clipboard worker only when the user opted in.
            let _ = weak.update(cx, |shell, _cx| {
                if shell.shell_config.shell.clipboard_history {
                    shell.start_clipboard_worker();
                }
            });

            // The watcher is missing when it did not start or the shell is
            // closing.
            let started = crate::services::network::watch();
            let started = weak.update(cx, |shell, _cx| {
                shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Network, started)
            });
            if let Ok(Some(network_updates)) = started {
                let network_shell = weak.clone();
                cx.spawn(async move |cx| {
                    while let Ok(status) = network_updates.recv().await {
                        if network_shell.update(cx, |shell, cx| {
                            shell.network_status = status;
                            cx.notify();
                        }).is_err() {
                            break;
                        }
                    }
                }).detach();
            }

            // Startup: spawn media worker.
            let _ = weak.update(cx, |shell, _cx| {
                let started = crate::services::mpris_worker::MediaWorker::spawn();
                if let Some(worker) = shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Media, started)
                {
                    let _ = worker
                        .cmd_tx
                        .send(crate::services::mpris_worker::MediaCommand::Refresh);
                    shell.media_worker = Some(worker);
                }
            });

            // Startup: spawn battery worker.
            let _ = weak.update(cx, |shell, _cx| {
                let started = crate::services::battery_worker::BatteryWorker::spawn();
                if let Some(worker) = shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Battery, started)
                {
                    let _ = worker
                        .cmd_tx
                        .send(crate::services::battery_worker::BatteryCommand::Read);
                    shell.battery_worker = Some(worker);
                }
            });

            // Startup: spawn backlight worker.
            let _ = weak.update(cx, |shell, _cx| {
                let started = crate::services::backlight_worker::BacklightWorker::spawn(
                    shell.display_socket.clone(),
                );
                if let Some(worker) = shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Backlight, started)
                {
                    let _ = worker
                        .cmd_tx
                        .send(crate::services::backlight_worker::BacklightCommand::Read);
                    shell.backlight_worker = Some(worker);
                    shell.sync_brightness_session();
                }
            });

            // Startup: spawn serialized volume worker.
            let _ = weak.update(cx, |shell, _cx| {
                let started = crate::services::volume_worker::VolumeWorker::spawn();
                if let Some(worker) = shell
                    .failure_history
                    .record_start(crate::services::diagnostics::Worker::Volume, started)
                {
                    let _ = worker
                        .cmd_tx
                        .send(crate::services::volume_worker::VolumeCommand::Read);
                    shell.volume_worker = Some(worker);
                }
            });

            // Startup: apply saved static wallpaper if configured.
            let _ = weak.update(cx, |shell, cx| {
                let settings = shell.wallpaper_runtime.settings().clone();
                if settings.mode == crate::services::wallpaper::WallpaperMode::Static
                    && let Some(path) = settings.static_path.clone()
                {
                    shell.apply_wallpaper_static(path);
                } else if settings.mode == crate::services::wallpaper::WallpaperMode::Slideshow
                    && let Some(folder) = settings.slideshow_folder.clone()
                {
                    let interval = settings.interval_seconds;
                    let _ = shell.apply_wallpaper_slideshow(folder, interval);
                }
                cx.notify();
            });

            // Poll loop: handle results from startup and Apply.
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let result = weak.update(cx, |shell, cx| {
                    // Advance slideshow if active.
                    if shell.wallpaper_runtime.slideshow_active
                        && shell.wallpaper_runtime.advance_slideshow().is_some()
                    {
                        cx.notify();
                    }
                    // Poll the shell configuration runtime (non-blocking).
                    shell.poll_shell_config_result(cx);
                    // Poll volume worker (non-blocking).
                    shell.poll_volume_results(cx);
                    // Poll tray worker (non-blocking).
                    if let Some(worker) = &shell.tray_worker {
                        while let Ok(result) = worker.result_rx.try_recv() {
                            match result {
                                crate::services::tray_worker::TrayResult::Watcher(claim) => {
                                    shell.tray_status = claim.into();
                                    cx.notify();
                                }
                                crate::services::tray_worker::TrayResult::RegistrationFailed(error) => {
                                    shell.tray_status = crate::services::diagnostics::RuntimeStatus::Unavailable(error);
                                    cx.notify();
                                }
                                crate::services::tray_worker::TrayResult::Items(items) => {
                                    shell.tray_dock.clear_trays();
                                    for (_, image) in std::mem::take(&mut shell.tray_images) {
                                        cx.drop_image(image, None);
                                    }
                                    for item in items {
                                        if let Some(image) = item.image {
                                            shell.tray_images.insert(item.entry.identity(), image);
                                        }
                                        shell.tray_dock.register_tray(item.entry);
                                    }
                                    cx.notify();
                                }
                                crate::services::tray_worker::TrayResult::Menu(request, result) => {
                                    if request == shell.tray_menu_request && let Some(menu) = &mut shell.tray_menu {
                                        menu.items = Some(result);
                                        cx.notify();
                                    }
                                }
                                crate::services::tray_worker::TrayResult::Activated => {
                                    cx.notify();
                                }
                                crate::services::tray_worker::TrayResult::ActivateFailed(
                                    error,
                                ) => {
                                    shell.osd.fail(Mishap::TrayItem, error, &mut shell.failure_history);
                                    cx.notify();
                                }
                            }
                        }
                    }
                    // Poll launcher worker (non-blocking).
                    let launcher_results: Vec<crate::services::app_launcher::LauncherResult> = shell
                        .launcher_worker
                        .as_ref()
                        .map(|worker| {
                            let mut results = Vec::new();
                            while let Ok(result) = worker.result_rx.try_recv() {
                                results.push(result);
                            }
                            results
                        })
                        .unwrap_or_default();
                    for result in launcher_results {
                        match result {
                            crate::services::app_launcher::LauncherResult::Catalog(catalog) => {
                                shell.app_catalog = catalog;
                                shell.launcher_catalog_loaded = true;
                                shell.refresh_dock();
                                shell.sync_rcomp_dock(cx);
                                if let Some(launcher) = &shell.launcher_entity {
                                    launcher.update(cx, |_launcher, cx| cx.notify());
                                }
                                cx.notify();
                            }
                            crate::services::app_launcher::LauncherResult::Started { id, request, .. } => {
                                let name = shell
                                    .app_catalog
                                    .get(&id)
                                    .map(|entry| entry.name.clone())
                                    .unwrap_or_else(|| id.clone());
                                shell.osd.show(format!("Launched {name}"));
                                if shell.pending_picker_launch == Some(request) {
                                    shell.close_launcher(cx);
                                }
                                cx.notify();
                            }
                            crate::services::app_launcher::LauncherResult::Failed { id, message, request } => {
                                if shell.pending_picker_launch == Some(request) {
                                    shell.pending_picker_launch = None;
                                }
                                let name = shell
                                    .app_catalog
                                    .get(&id)
                                    .map(|entry| entry.name.clone())
                                    .unwrap_or_else(|| id.clone());
                                shell.osd.fail(Mishap::Launch { name }, message, &mut shell.failure_history);
                                cx.notify();
                            }
                        }
                    }
                    // Poll the optional clipboard worker (non-blocking).
                    let clipboard_results: Vec<
                        crate::services::clipboard_worker::ClipboardWorkerResult,
                    > = shell
                        .clipboard_worker
                        .as_ref()
                        .map(|worker| {
                            let mut results = Vec::new();
                            while let Ok(result) = worker.result_rx.try_recv() {
                                results.push(result);
                            }
                            results
                        })
                        .unwrap_or_default();
                    for result in clipboard_results {
                        match result {
                            crate::services::clipboard_worker::ClipboardWorkerResult::Ready => {
                                shell.clipboard_status =
                                    crate::services::clipboard_history::ClipboardStatus::Ready;
                            }
                            crate::services::clipboard_worker::ClipboardWorkerResult::Text(text) => {
                                if !shell.clipboard_clear_pending {
                                    shell.clipboard_history.insert(text);
                                }
                                shell.clipboard_status =
                                    crate::services::clipboard_history::ClipboardStatus::Ready;
                            }
                            crate::services::clipboard_worker::ClipboardWorkerResult::Cleared => {
                                shell.clipboard_history.clear();
                                shell.clipboard_clear_pending = false;
                            }
                            crate::services::clipboard_worker::ClipboardWorkerResult::TransferFailed(
                                error,
                            ) => {
                                shell.failure_history
                                    .record("Read clipboard selection", error.clone());
                                shell.clipboard_status =
                                    crate::services::clipboard_history::ClipboardStatus::TransferFailed(error);
                            }
                            crate::services::clipboard_worker::ClipboardWorkerResult::Unavailable(
                                error,
                            ) => {
                                shell.clipboard_clear_pending = false;
                                shell.clipboard_status =
                                    crate::services::clipboard_history::ClipboardStatus::Unavailable(error);
                            }
                        }
                        if let Some(entity) = &shell.clipboard_entity {
                            entity.update(cx, |_view, cx| cx.notify());
                        }
                        cx.notify();
                    }
                    // Poll media worker (non-blocking).
                    if let Some(worker) = &shell.media_worker {
                        while let Ok(result) = worker.result_rx.try_recv() {
                            match result {
                                crate::services::mpris_worker::MediaResult::Players(infos) => {
                                    let players = infos.into_iter().map(|info| {
                                        use crate::services::device_state::{MediaPlayerState, PlaybackStatus};
                                        use crate::services::mpris::MediaStatus;
                                        MediaPlayerState {
                                            player: info.player,
                                            status: match info.status {
                                                MediaStatus::Playing => PlaybackStatus::Playing,
                                                MediaStatus::Paused => PlaybackStatus::Paused,
                                                MediaStatus::Stopped => PlaybackStatus::Stopped,
                                            },
                                            title: info.title,
                                            artist: info.artist,
                                        }
                                    });
                                    if shell.device_state.replace_media_players(players) {
                                        cx.notify();
                                    }
                                }
                                crate::services::mpris_worker::MediaResult::ActionConfirmed => {
                                    cx.notify();
                                }
                                crate::services::mpris_worker::MediaResult::ActionFailed(
                                    error,
                                ) => {
                                    shell.osd.fail(Mishap::Media, &error, &mut shell.failure_history);
                                    cx.notify();
                                }
                            }
                        }
                    }
                    // Poll battery worker (non-blocking).
                    if let Some(worker) = &shell.battery_worker {
                        while let Ok(result) = worker.result_rx.try_recv() {
                            match result {
                                crate::services::battery_worker::BatteryResult::Reading(r) => {
                                    let battery = crate::services::device_state::BatteryState {
                                            percentage: r.percentage,
                                            charging: r.charging,
                                            discharging: r.discharging,
                                        };
                                    if shell.device_state.battery() == Some(&battery) && !shell.battery_unavailable {
                                        continue;
                                    }
                                    shell.device_state.set_battery(battery);
                                    shell.battery_unavailable = false;
                                    cx.notify();
                                }
                                crate::services::battery_worker::BatteryResult::Unavailable => {
                                    if shell.battery_unavailable {
                                        continue;
                                    }
                                    shell.device_state.remove_battery();
                                    shell.battery_unavailable = true;
                                    cx.notify();
                                }
                            }
                        }
                    }
                    // Poll backlight worker (non-blocking).
                    if let Some(worker) = &shell.backlight_worker {
                        while let Ok(result) = worker.result_rx.try_recv() {
                            match result {
                                crate::services::backlight_worker::BacklightResult::Reading(d) => {
                                    let pct = d.percentage();
                                    if shell.brightness_level == Some(pct)
                                        && shell.brightness_request.is_none_or(|pending| pending == pct)
                                    {
                                        continue;
                                    }
                                    // A plain reading that differs from the
                                    // slider's request means the level changed
                                    // elsewhere, so the request is no longer a
                                    // base for the next step.
                                    if shell
                                        .brightness_request
                                        .is_some_and(|pending| pending != pct)
                                    {
                                        shell.brightness_request = None;
                                    }
                                    if shell
                                        .brightness_level
                                        .is_some_and(|previous| previous != pct)
                                    {
                                        shell.osd.show_level("Brightness", pct);
                                    }
                                    shell.brightness_level = Some(pct);
                                    cx.notify();
                                }
                                crate::services::backlight_worker::BacklightResult::Adjusted(d) => {
                                    let pct = d.percentage();
                                    // The last step landed where the slider
                                    // asked, so the request is complete.
                                    if shell.brightness_request == Some(pct) {
                                        shell.brightness_request = None;
                                    }
                                    shell.osd.show_level("Brightness", pct);
                                    shell.brightness_level = Some(pct);
                                    cx.notify();
                                }
                                crate::services::backlight_worker::BacklightResult::Unavailable => {
                                    if shell.brightness_level.is_none() && shell.brightness_request.is_none() {
                                        continue;
                                    }
                                    shell.brightness_level = None;
                                    shell.brightness_request = None;
                                    cx.notify();
                                }
                                crate::services::backlight_worker::BacklightResult::Error(e) => {
                                    shell.brightness_request = None;
                                    shell.osd.fail(Mishap::Brightness, &e, &mut shell.failure_history);
                                    cx.notify();
                                }
                                crate::services::backlight_worker::BacklightResult::Output {
                                    name, value, adjusted,
                                } => {
                                    if shell.output_router.outputs().any(|output| output.name() == name) {
                                        if !adjusted && let Ok(reading) = &value
                                            && shell.display_brightness.get(&name).and_then(|v| v.as_ref().ok()) == Some(reading) {
                                            continue;
                                        }
                                        if let Err(error) = &value {
                                            if adjusted {
                                                shell.osd
                                                    .fail(Mishap::Brightness, error, &mut shell.failure_history);
                                            }
                                        } else if adjusted && let Ok(reading) = &value {
                                            let label = if reading.hdr_nits.is_some() {
                                                "SDR white level"
                                            } else {
                                                "Brightness"
                                            };
                                            shell.osd.show_level(label, reading.percent);
                                        }
                                        shell.display_brightness.insert(name, value);
                                        cx.notify();
                                    }
                                }
                            }
                        }
                    }
                    // Expire the OSD notice and keep its pill in step.
                    let now = std::time::Instant::now();
                    shell.sync_osd(now, cx);
                    if shell.dock_reveal.due(now) {
                        shell.sync_rcomp_dock(cx);
                    }
                    // Detect notification changes.
                    let current_rev = shell
                        .notification_coordinator
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .state()
                        .revision();
                    shell.sync_notification_toast(current_rev, cx);
                    let polled = shell.poll_wallpaper_results();
                    if polled.is_some() {
                        cx.notify();
                    }
                    polled
                });
                match result {
                    Ok(Some(result)) => {
                        let Ok(save) =
                            weak.update(cx, |shell, cx| shell.show_wallpaper_result(result, cx))
                        else {
                            break;
                        };
                        if let Some(save) = save {
                            let _ = wallpaper_saves.try_send(save);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        })
        .detach();

        let preferred_output = std::env::var(OUTPUT_ENV)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .or_else(|| shell_config.shell.bar_output.clone());

        let mut shell = Self::build_state(
            cx,
            tokens,
            startup,
            runtimes,
            session,
            preferred_output,
            display,
        );
        if !shell.offline_mode {
            shell.start_polkit_agent(cx);
            match meniscus_client::AppearanceClient::spawn() {
                Ok(client) => {
                    shell._appearance_subscription = Some(cx.spawn(async move |this, cx| {
                        while let Some(snapshot) = client.next().await {
                            let ok = this
                                .update(cx, |shell, cx| {
                                    let mut prefs = shell.tokens.preferences();
                                    snapshot.apply_to(&mut prefs);
                                    shell.tokens.set_preferences(prefs);
                                    if let Some(accent) = snapshot.accent {
                                        shell.tokens.set_wallpaper_accent(Some(accent));
                                    }
                                    cx.notify();
                                })
                                .is_ok();
                            if !ok {
                                break;
                            }
                        }
                    }));
                }
                Err(error) => {
                    warn!("could not start the appearance client: {error}");
                }
            }
        }
        if let Some(error) = sensors_failure {
            shell
                .failure_history
                .record_start_failure(crate::services::diagnostics::Worker::Sensors, &error);
        }
        if let Some(error) = manifest_error {
            warn!("{error}; using the built-in tokens");
            shell
                .failure_history
                .record("Load tokens.toml", crate::Error::from(error));
        }
        shell
    }

    /// Build the shell state on `runtimes` without starting runtime services.
    ///
    /// The production constructor starts each service after this state is
    /// built. Offline scenario tests use this path so they never contact a
    /// compositor, session bus, audio device, or power service. They start
    /// `runtimes` with [`StartupRuntimes::start_for_test`].
    #[cfg(test)]
    pub(in crate::ui) fn new_for_test(cx: &mut Context<Self>, runtimes: StartupRuntimes) -> Self {
        let startup = StartupSettings {
            shell: runtimes.shell_config.settings().clone(),
            wallpaper: runtimes.wallpaper.settings().clone(),
            clock: chrono::Local::now(),
            meniscus: Default::default(),
            manifest_error: None,
        };
        let tokens = Tokens::default();
        Self::build_state(
            cx,
            tokens,
            startup,
            runtimes,
            Session::disabled(),
            None,
            crate::services::display_socket::DisplayEnvironment::default(),
        )
    }

    /// Build the common shell state used by production and offline tests.
    fn build_state(
        cx: &mut Context<Self>,
        tokens: Tokens,
        startup: StartupSettings,
        runtimes: StartupRuntimes,
        session: Session,
        preferred_output: Option<String>,
        display: crate::services::display_socket::DisplayEnvironment,
    ) -> Self {
        let StartupSettings {
            shell: shell_config,
            clock,
            ..
        } = startup;
        let offline_mode = session.is_inert();
        let crate::services::display_socket::DisplayEnvironment {
            socket: display_socket,
            capabilities,
        } = display;
        let mut backdrops = backdrop::Backdrops::default();
        backdrops.set_material_manager(capabilities.material_manager);
        let subscription = if offline_mode {
            None
        } else {
            let entity = cx.entity();
            Some(cx.observe_displays(move |event, cx| {
                entity.update(cx, |shell, cx| shell.handle_display_event(event, cx));
            }))
        };

        Self {
            tokens,
            coordinator: Coordinator::default(),
            session,
            status: ConnectionStatus::Connecting,
            availability: SessionAvailability::default(),
            output_colors: Default::default(),
            color_pending: false,
            color_error: None,
            generation: SessionGeneration::INITIAL,
            clock,
            overview: OverviewConfirmedState::default(),
            capture_controller: None,
            overview_panel: None,
            overview_panel_entity: None,
            overview_window_request: None,
            settings_entity: None,
            popup_backdrops: HashMap::new(),
            chooser_host: None,
            display_socket,
            system_menu_window: None,
            system_menu_entry: None,
            system_menu_request: None,
            system_scroll: system_menu::SystemScroll::default(),
            clipboard_worker: None,
            clipboard_history: crate::services::clipboard_history::ClipboardHistory::default(),
            auth_queue: crate::services::auth_prompt::AuthPromptQueue::default(),
            polkit_agent: None,
            auth_prompt_window: None,
            auth_prompt_window_request: None,
            clipboard_status: if shell_config.shell.clipboard_history {
                crate::services::clipboard_history::ClipboardStatus::Starting
            } else {
                crate::services::clipboard_history::ClipboardStatus::Disabled
            },
            clipboard_clear_pending: false,
            clipboard_window: None,
            clipboard_entity: None,
            clipboard_window_request: None,
            wallpaper_runtime: runtimes.wallpaper,
            wallpaper_user_apply_generation: None,
            brightness_level: None,
            brightness_request: None,
            display_brightness: Default::default(),
            keyboard_layout: None,
            keyboard_switch_pending: false,
            device_state: crate::services::device_state::DeviceServiceState::default(),
            network_status: crate::services::network::NetworkStatus::default(),
            weather: None,
            sensors: cx.new(|_| Default::default()),
            lock_keys: [false; 2],
            keep_awake: None,
            keep_awake_pending: false,
            volume_worker: None,
            volume_request: None,
            osd: osd::Osd::default(),
            backlight_worker: None,
            battery_worker: None,
            media_worker: None,
            tray_worker: None,
            tray_menu: None,
            tray_menu_request: 0,
            tray_images: Default::default(),
            tray_status: crate::services::diagnostics::RuntimeStatus::Pending,
            tray_dock: crate::services::tray_dock_state::TrayDockState::default(),
            app_catalog: crate::services::app_launcher::AppCatalog::default(),
            launcher_catalog_loaded: false,
            launcher_worker: None,
            next_launch_id: 0,
            pending_picker_launch: None,
            launcher_window: None,
            launcher_entity: None,
            launcher_window_request: None,
            dock_apps: Vec::new(),
            active_workspace_floating: false,
            dock_window: None,
            dock_request: None,
            dock_target: None,
            dock_reveal: dock::EdgeReveal::default(),
            shell_config: shell_config.clone(),
            shell_config_runtime: runtimes.shell_config,
            keyboard_name: None,
            last_notification_revision: 0,
            notification_dnd: false,
            notification_toast: Default::default(),
            notification_toast_notice: None,
            toast_window: None,
            toast_request: None,
            notification_commands: None,
            notification_server_thread: None,
            notification_status: std::sync::Arc::new(std::sync::Mutex::new(
                crate::services::diagnostics::RuntimeStatus::Pending,
            )),
            volume_error: None,
            battery_unavailable: false,
            failure_history: crate::services::diagnostics::FailureHistory::default(),
            notification_coordinator: std::sync::Arc::new(std::sync::Mutex::new(
                crate::services::notification_state::NotificationCoordinator::default(),
            )),
            capture_instance: 0,
            screenshot_job: None,
            bar_window: None,
            bar_light: Default::default(),
            bar_refraction: Default::default(),
            drag_hidden_bar: None,
            tooltips: Default::default(),
            workspace_drag: workspace_drag::WorkspaceDrag::default(),
            drag_elasticity: workspace_drag::DEFAULT_ELASTICITY,
            bar_target: None,
            background_surfaces: std::collections::BTreeMap::new(),
            background_image: None,
            backdrops,
            material_manager: capabilities.material_manager,
            wallpaper_border_queued: false,
            bar_open_pending: false,
            output_router: OutputRouter::default(),
            monitor_refresh_in_flight: false,
            monitor_refresh_needed: false,
            gaming_monitor_poll: None,
            preferred_output,
            _appearance_subscription: None,
            offline_mode,
            _display_subscription: subscription,
        }
    }
}

impl Render for ShellApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let handle = window.window_handle();
        let hidden = self.bar_window == Some(handle) && self.workspace_drag.window().is_some();
        if hidden && self.drag_hidden_bar != Some(handle) {
            self.drag_hidden_bar = Some(handle);
            self.bar_light = Default::default();
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
            window.set_input_region(Some(&[]));
        } else if !hidden && self.drag_hidden_bar == Some(handle) {
            self.drag_hidden_bar = None;
            window.set_background_appearance(materials::glass_window_background(&self.tokens));
            window.set_input_region(None);
        }
        let viewport = window.viewport_size();
        if hidden || viewport.width <= px(0.) || viewport.height <= px(0.) {
            div().size_full().into_any_element()
        } else {
            bar::render(self, window, cx).into_any_element()
        }
    }
}

/// Find the display that matches a Hyprland monitor name.
///
/// GPUI derives the display UUID from the Wayland output name, so the same
/// name resolves to the same display on both sides.
pub(super) fn display_for_output(
    displays: &[Rc<dyn PlatformDisplay>],
    name: &str,
) -> Option<Rc<dyn PlatformDisplay>> {
    let uuid = Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes());
    displays
        .iter()
        .find(|display| display.uuid().ok() == Some(uuid))
        .cloned()
}
