//! Starts GPUI, loads the fonts, and opens what the run mode asks for.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::QuitMode;
use log::{error, warn};
use meniscus_ui::fonts::{FontPreferences, emoji_font_file, load_emoji_fallback};

use super::{
    args::{Args, RunMode},
    print,
};
use crate::services::command_server::{CommandServer, Shutdown};
use crate::ui::{greeter, harness, shell};
use crate::{capture, services, theme};

static COMMAND_WORKER: Mutex<Option<(Shutdown, std::thread::JoinHandle<()>)>> = Mutex::new(None);

/// What the run modes reported by the time GPUI quit.
pub(super) struct Outcome {
    pub layer_shell_failed: bool,
    pub greeter_failed: bool,
    pub capture_failed: bool,
    pub capture_received_frame: bool,
}

/// Runs GPUI in the mode `args` chose, and returns once it has quit and the
/// command socket worker has stopped.
#[expect(clippy::disallowed_methods, reason = "legacy: lane 14")]
pub(super) fn launch(args: Args) -> Outcome {
    let Args {
        mode,
        smoke_test_seconds,
        layer_shell_test_seconds,
        capture_test_seconds,
        capture_target_app_id,
        greeter,
        ..
    } = args;

    let layer_shell_failed = Rc::new(Cell::new(false));
    let greeter_failed = Rc::new(Cell::new(false));
    let capture_failed = Arc::new(AtomicBool::new(false));
    let capture_received_frame = Arc::new(AtomicBool::new(false));

    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(meniscus_ui::icons::Assets)
        .run({
            let layer_shell_failed = layer_shell_failed.clone();
            let greeter_failed = greeter_failed.clone();
            let capture_failed = Arc::clone(&capture_failed);
            let capture_received_frame = Arc::clone(&capture_received_frame);
            move |cx| {
                let open_mode =
                    move |cx: &mut gpui::App, clock, tokens: Option<theme::Tokens>| match mode {
                        RunMode::Greeter => {
                            if let Some(config) = greeter
                                && let Err(error) =
                                    greeter::open(config, clock, tokens.unwrap_or_default(), cx)
                            {
                                error!("greeter: {error}");
                                greeter_failed.set(true);
                                cx.quit();
                            }
                        }
                        RunMode::Normal => {
                            // Own the shutdown handle and worker join handle
                            // before asynchronous binding begins, so an
                            // immediate exit still joins the worker.
                            let (cmd_tx, cmd_rx) = async_channel::bounded(1);
                            match Shutdown::pair() {
                                Ok((shutdown, shutdown_signal)) => {
                                    let worker = std::thread::Builder::new()
                                        .name(services::thread_name::COMMAND_SOCKET.into())
                                        .spawn(move || {
                                            // While another rshell owns the
                                            // socket, the worker waits for it
                                            // here and keeps the command
                                            // channel open.
                                            match CommandServer::bind_when_free(&shutdown_signal) {
                                                Ok(Some(server)) => {
                                                    if let Err(error) =
                                                        server.serve(&cmd_tx, shutdown_signal)
                                                    {
                                                        warn!(
                                                            "the command socket stopped: {error}"
                                                        );
                                                    }
                                                }
                                                // The shell quit before the socket was free.
                                                Ok(None) => {}
                                                Err(error) => {
                                                    warn!(
                                                        "failed to open the command socket: {error}"
                                                    );
                                                }
                                            }
                                        });
                                    // Without the worker the command channel
                                    // closes, as it does when the socket
                                    // cannot bind.
                                    match worker {
                                        Ok(handle) => {
                                            *COMMAND_WORKER
                                                .lock()
                                                .unwrap_or_else(PoisonError::into_inner) =
                                                Some((shutdown, handle));
                                        }
                                        Err(error) => {
                                            error!(
                                                "failed to start the command socket thread: {error}"
                                            );
                                        }
                                    }
                                }
                                Err(error) => {
                                    error!("failed to open the command shutdown socket: {error}");
                                    drop(cmd_tx);
                                }
                            }
                            shell::open_shell(cx, cmd_rx);
                        }
                        RunMode::SmokeTest => harness::open_smoke_window(cx, smoke_test_seconds),
                        RunMode::LayerShellTest => match harness::layer_shell::open(cx) {
                            Ok(()) => {
                                print::layer_shell_test_opened(layer_shell_test_seconds);
                                cx.spawn(async move |cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_secs(layer_shell_test_seconds))
                                        .await;
                                    print::layer_shell_test_requesting_shutdown();
                                    cx.update(|cx| cx.quit());
                                })
                                .detach();
                            }
                            Err(error) => {
                                print::layer_shell_test_failed(&error);
                                layer_shell_failed.set(true);
                                cx.spawn(async move |cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(100))
                                        .await;
                                    cx.update(|cx| cx.quit());
                                })
                                .detach();
                            }
                        },
                        RunMode::CaptureTest => {
                            let options = capture::CaptureOptions {
                                target_app_id: capture_target_app_id,
                                target_address: None,
                            };
                            match harness::capture_test::open(
                                cx,
                                options,
                                Arc::clone(&capture_failed),
                                Arc::clone(&capture_received_frame),
                            ) {
                                Ok(_) => {
                                    print::capture_test_opened(capture_test_seconds);
                                    cx.spawn(async move |cx| {
                                        cx.background_executor()
                                            .timer(Duration::from_secs(capture_test_seconds))
                                            .await;
                                        print::capture_test_requesting_shutdown();
                                        cx.update(|cx| cx.quit());
                                    })
                                    .detach();
                                }
                                Err(error) => {
                                    print::capture_test_failed(&error);
                                    capture_failed.store(true, Ordering::Release);
                                    cx.spawn(async move |cx| {
                                        cx.background_executor()
                                            .timer(Duration::from_millis(100))
                                            .await;
                                        cx.update(|cx| cx.quit());
                                    })
                                    .detach();
                                }
                            }
                        }
                    };
                let text_system = Arc::clone(cx.text_system());
                cx.spawn(async move |cx| {
                    let (families, clock, tokens) = cx
                        .background_executor()
                        .spawn(async move {
                            let (families, files) =
                                FontPreferences::default().resolve_fontconfig_with_files();
                            let installed = text_system.all_font_names();
                            let font_file = emoji_font_file().or(files.emoji);
                            load_emoji_fallback(&text_system, &installed, font_file.as_deref());
                            // The greeter has no shell to take its tokens from.
                            let tokens = (mode == RunMode::Greeter).then(greeter::load_tokens);
                            (families, chrono::Local::now(), tokens)
                        })
                        .await;
                    cx.update(move |cx| {
                        cx.set_global(families);
                        open_mode(cx, clock, tokens);
                    });
                })
                .detach();
            }
        });

    let command_worker = COMMAND_WORKER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some((shutdown, handle)) = command_worker {
        shutdown.request();
        let _ = handle.join();
    }

    Outcome {
        layer_shell_failed: layer_shell_failed.get(),
        greeter_failed: greeter_failed.get(),
        capture_failed: capture_failed.load(Ordering::Acquire),
        capture_received_frame: capture_received_frame.load(Ordering::Acquire),
    }
}
