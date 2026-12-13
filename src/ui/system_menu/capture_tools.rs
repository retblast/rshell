//! Screenshot and recording controls in the system menu.

use std::time::{Duration, Instant};

use gpui_kit::{Context, div, prelude::*, px};

use crate::services::screen_capture::{self, Target, Tools};
use crate::theme::{ControlState, Tokens, controls, materials};
use crate::ui::osd::Mishap;
use crate::ui::shell::ShellApp;

use super::view::SystemMenu;

pub(super) struct CapturePage {
    tools: Option<Tools>,
    cursor: bool,
    save: bool,
    delay: bool,
    scroll: controls::PageScroll,
}

impl Default for CapturePage {
    fn default() -> Self {
        Self {
            tools: None,
            cursor: false,
            save: true,
            delay: false,
            scroll: controls::PageScroll::default(),
        }
    }
}

pub(in crate::ui) enum CaptureJob {
    Screenshot,
    Recording {
        stop: async_channel::Sender<()>,
        started: Option<Instant>,
        stopping: bool,
    },
}

impl CapturePage {
    fn delay(&self) -> Duration {
        if self.delay {
            Duration::from_secs(3)
        } else {
            Duration::from_millis(150)
        }
    }
}

impl ShellApp {
    fn start_screenshot(&mut self, target: Target, page: &CapturePage, cx: &mut Context<Self>) {
        let Some(display) = self.display_socket.clone() else {
            return;
        };
        if self.screenshot_job.is_some() {
            return;
        }
        let (cursor, save, delay) = (page.cursor, page.save, page.delay());
        let session = self.state().session();
        self.screenshot_job = Some(CaptureJob::Screenshot);
        self.close_system_menu(cx);
        cx.spawn(async move |shell, cx| {
            let executor = cx.background_executor().clone();
            executor.timer(delay).await;
            let still_present = shell.update(cx, |shell, _| {
                let state = shell.state();
                state.session() == session
                    && match &target {
                        Target::Window { window, .. } => state.window(window.id()) == Some(window),
                        Target::Output(name) => shell.output_names().contains(name),
                        Target::Screen | Target::Region => true,
                    }
            });
            let Ok(still_present) = still_present else {
                return;
            };
            let result = if still_present {
                executor
                    .spawn(screen_capture::screenshot(display, target, cursor, save))
                    .await
            } else {
                Err(crate::Error::custom(
                    "The selected display or window changed before capture",
                ))
            };
            let _ = shell.update(cx, |shell, cx| {
                shell.screenshot_job = None;
                match result {
                    Ok(Some(shot)) => {
                        if let Some(path) = &shot.saved {
                            log::info!("screenshot saved to {}", path.display());
                        }
                        match shot.clipboard {
                            Ok(()) if shot.saved.is_some() => {
                                shell.osd.show("Screenshot saved and copied")
                            }
                            Ok(()) => shell.osd.show("Screenshot copied"),
                            Err(error) => shell.osd.fail(
                                Mishap::ScreenshotClipboard,
                                error,
                                &mut shell.failure_history,
                            ),
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        shell
                            .osd
                            .fail(Mishap::Screenshot, error, &mut shell.failure_history)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_recording(&mut self, output: Option<String>, delay: Duration, cx: &mut Context<Self>) {
        let Some(display) = self.display_socket.clone() else {
            return;
        };
        if self.screenshot_job.is_some() {
            return;
        }
        let (stop, stop_rx) = async_channel::bounded(1);
        let (started, started_rx) = async_channel::bounded(1);
        self.screenshot_job = Some(CaptureJob::Recording {
            stop,
            started: None,
            stopping: false,
        });
        self.close_system_menu(cx);
        let work = cx.background_executor().spawn(async move {
            async_io::Timer::after(delay).await;
            screen_capture::record(display, output, stop_rx, started).await
        });
        cx.spawn(async move |shell, cx| {
            if started_rx.recv().await.is_ok() {
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(CaptureJob::Recording {
                        started, stopping, ..
                    }) = &mut shell.screenshot_job
                    {
                        *started = Some(Instant::now());
                        if !*stopping {
                            shell.osd.show("Screen recording started");
                        }
                    }
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.screenshot_job = None;
                match result {
                    Ok(Some(path)) => {
                        log::info!("screen recording saved to {}", path.display());
                        shell.osd.show("Screen recording saved");
                    }
                    Ok(None) => {}
                    Err(error) => {
                        shell
                            .osd
                            .fail(Mishap::ScreenRecording, error, &mut shell.failure_history);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(CaptureJob::Recording { stop, stopping, .. }) = &mut self.screenshot_job
            && !*stopping
        {
            let _ = stop.try_send(());
            *stopping = true;
            cx.notify();
        }
    }
}

impl SystemMenu {
    pub(super) fn open_capture_tools(&mut self, cx: &mut Context<Self>) {
        self.capture_page = Some(CapturePage::default());
        let tools = cx
            .background_executor()
            .spawn(screen_capture::available_tools());
        cx.spawn(async move |menu, cx| {
            let tools = tools.await;
            let _ = menu.update(cx, |menu, cx| {
                if let Some(page) = &mut menu.capture_page {
                    page.tools = Some(tools);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |menu, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let result = menu.update(cx, |menu, cx| {
                    let recording = menu.capture_page.is_some()
                        && matches!(
                            menu.shell.read(cx).screenshot_job,
                            Some(CaptureJob::Recording { .. })
                        );
                    if recording {
                        cx.notify();
                    }
                    recording
                });
                if !matches!(result, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn capture_tools(
        &self,
        page: &CapturePage,
        tokens: &Tokens,
        cx: &Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let (_, _, secondary) = materials::frost_palette(tokens);
        let shell = self.shell.read(cx);
        let list = div()
            .id("capture-tools")
            .min_h(px(0.))
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let list = controls::ring_room(list, controls::FocusShape::Rectangle, tokens);
        let mut list = controls::reveal_focus(list, &page.scroll, tokens);
        match &shell.screenshot_job {
            Some(CaptureJob::Recording {
                started, stopping, ..
            }) => {
                let label = if *stopping {
                    "Finishing recording…".to_owned()
                } else if let Some(started) = started {
                    let seconds = started.elapsed().as_secs();
                    format!("Stop recording · {:02}:{:02}", seconds / 60, seconds % 60)
                } else {
                    "Cancel recording".to_owned()
                };
                let shell = self.shell.clone();
                return list.child(
                    controls::droplet_button(
                        "stop-recording",
                        label,
                        controls::Tone::Danger,
                        tokens,
                    )
                    .when(!*stopping, |button| {
                        button.on_click(move |_, _, cx| {
                            shell.update(cx, |shell, cx| shell.stop_recording(cx));
                        })
                    }),
                );
            }
            Some(CaptureJob::Screenshot) => return list.child("Taking a screenshot…"),
            None => {}
        }
        if shell.display_socket.is_none() {
            return list.child("Capture is unavailable without a compositor");
        }
        let Some(tools) = &page.tools else {
            return list.child("Checking capture tools…");
        };
        list = list.child(div().text_color(secondary).child("Screenshot"));
        if !tools.clipboard {
            list = list.child(
                div()
                    .text_color(secondary)
                    .child("Clipboard copy requires wl-copy"),
            );
        }
        if tools.grim {
            list = list.child(self.screenshot_target(
                "capture-screen".to_owned(),
                "All displays".to_owned(),
                || Target::Screen,
                tokens,
                cx,
            ));
            for name in shell.output_names() {
                list = list.child(self.screenshot_target(
                    format!("capture-output-{name}"),
                    format!("Display {name}"),
                    move || Target::Output(name.clone()),
                    tokens,
                    cx,
                ));
            }
            if tools.slurp {
                list = list.child(self.screenshot_target(
                    "capture-region".to_owned(),
                    "Select region".to_owned(),
                    || Target::Region,
                    tokens,
                    cx,
                ));
            } else {
                list = list.child(
                    div()
                        .text_color(secondary)
                        .child("Region selection requires slurp"),
                );
            }
        } else {
            list = list.child(
                div()
                    .text_color(secondary)
                    .child("Screen capture requires grim"),
            );
        }
        for (index, window) in shell.state().windows().enumerate() {
            let address = window
                .id()
                .as_str()
                .strip_prefix("0x")
                .and_then(|value| u64::from_str_radix(value, 16).ok())
                .filter(|address| *address != 0);
            if let Some(address) = address {
                let title = if window.title().is_empty() {
                    window.app_id().unwrap_or("Window")
                } else {
                    window.title()
                };
                let label = format!("Window {} · {title}", index + 1);
                let window = window.clone();
                list = list.child(self.screenshot_target(
                    format!("capture-window-{address:x}"),
                    label,
                    move || Target::Window {
                        address,
                        window: window.clone(),
                    },
                    tokens,
                    cx,
                ));
            }
        }
        list = list.child(div().text_color(secondary).child("Record video"));
        if tools.recorder {
            let mut choices = shell
                .output_names()
                .into_iter()
                .map(Some)
                .collect::<Vec<_>>();
            if tools.slurp {
                choices.push(None);
            }
            for output in choices {
                let label = output.as_ref().map_or_else(
                    || "Record a region".to_owned(),
                    |name| format!("Record {name}"),
                );
                let shell = self.shell.clone();
                let delay = page.delay();
                list = list.child(controls::projective_press(
                    controls::projective_ghost(label.clone(), tokens, ControlState::Resting)
                        .child(controls::press_content(label, tokens))
                        .on_click(move |_, _, cx| {
                            let shell = shell.clone();
                            let output = output.clone();
                            cx.defer(move |cx| {
                                shell.update(cx, |shell, cx| {
                                    shell.start_recording(output, delay, cx)
                                })
                            });
                        }),
                    tokens,
                ));
            }
        } else {
            list = list.child(
                div()
                    .text_color(secondary)
                    .child("Recording requires wf-recorder"),
            );
        }
        list = list.child(div().text_color(secondary).child("Options"));
        for (id, label, current) in [
            (
                "capture-cursor",
                "Include cursor in screen and region captures",
                page.cursor,
            ),
            (
                "capture-save",
                "Save screenshot as well as copy it",
                page.save,
            ),
            (
                "capture-delay",
                "Wait three seconds before capture",
                page.delay,
            ),
        ] {
            list = list.child(controls::projective_press(
                controls::projective_toggle(id, label, current, tokens).when(
                    id != "capture-save" || tools.clipboard,
                    |toggle| {
                        toggle.on_click(cx.listener(move |menu, _, _, cx| {
                            if let Some(page) = &mut menu.capture_page {
                                match id {
                                    "capture-cursor" => page.cursor = !current,
                                    "capture-save" => page.save = !current,
                                    _ => page.delay = !current,
                                }
                                cx.notify();
                            }
                        }))
                    },
                ),
                tokens,
            ));
        }
        list
    }

    fn screenshot_target(
        &self,
        id: String,
        label: String,
        target: impl Fn() -> Target + 'static,
        tokens: &Tokens,
        cx: &Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        controls::projective_press(
            controls::projective_ghost(id, tokens, ControlState::Resting)
                .aria_label(label.clone())
                .child(controls::press_content(
                    div().min_w(px(0.)).truncate().child(label),
                    tokens,
                ))
                .on_click(cx.listener(move |menu, _, _, cx| {
                    if let Some(page) = &menu.capture_page {
                        let shell = menu.shell.clone();
                        let target = target();
                        let options = CapturePage {
                            save: page.save,
                            cursor: page.cursor,
                            delay: page.delay,
                            ..Default::default()
                        };
                        cx.defer(move |cx| {
                            shell.update(cx, |shell, cx| {
                                shell.start_screenshot(target, &options, cx)
                            })
                        });
                    }
                })),
            tokens,
        )
    }
}
