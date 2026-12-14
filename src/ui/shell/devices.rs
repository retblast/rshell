//! Brightness, volume, media, and Keep Awake.

use gpui_kit::Context;

use crate::ui::osd::Mishap;
use crate::ui::shell::ShellApp;

impl ShellApp {
    /// Adjust brightness by delta (positive = up, negative = down).
    pub fn adjust_brightness(&mut self, delta: i8) {
        self.brightness_request = None;
        self.send_brightness(delta);
    }

    /// Ask the brightness worker for a step.
    fn send_brightness(&mut self, delta: i8) {
        if let Some(worker) = &self.backlight_worker {
            if let Err(error) =
                worker
                    .cmd_tx
                    .send(crate::services::backlight_worker::BacklightCommand::Adjust(
                        delta,
                    ))
            {
                self.failure_history.record(
                    "Adjust screen brightness",
                    crate::Error::custom_from_err(error),
                );
            }
        } else {
            self.failure_history.record(
                "Adjust screen brightness",
                crate::Error::custom("the brightness worker is not running"),
            );
        }
    }

    pub fn brightness_level(&self) -> Option<u8> {
        self.brightness_level
    }

    /// Set the screen brightness to `percent`, from 0 to 100.
    ///
    /// The worker takes a step from the level it last read, so this sends the
    /// difference between the asked value and the last value asked for. With
    /// several steps in flight, they add up to the asked value instead of
    /// overshooting it.
    pub fn set_brightness(&mut self, percent: u8) {
        let Some(current) = self.brightness_level() else {
            return;
        };
        let target = percent.min(100);
        let base = self.brightness_request.unwrap_or(current);
        let delta = i16::from(target) - i16::from(base);
        if delta != 0 {
            self.brightness_request = Some(target);
            self.send_brightness(delta as i8);
        }
    }

    pub(in crate::ui) fn refresh_display_brightness(&mut self) {
        if !self.shell_config.shell.show_brightness {
            return;
        }
        let outputs: Vec<_> = self
            .output_router
            .outputs()
            .map(|output| output.name().to_owned())
            .collect();
        self.display_brightness
            .retain(|name, _| outputs.contains(name));
        self.display_brightness_request
            .retain(|name, _| outputs.contains(name));
        if let Some(worker) = &self.backlight_worker {
            let _ = worker
                .cmd_tx
                .send(crate::services::backlight_worker::BacklightCommand::ReadOutputs(outputs));
        }
    }

    pub(in crate::ui) fn adjust_display_brightness(&mut self, output: &str, steps: i8) {
        if steps == 0
            || !self.shell_config.shell.show_brightness
            || !self
                .output_router
                .outputs()
                .any(|route| route.name() == output)
            || !self
                .display_brightness
                .get(output)
                .is_some_and(Result::is_ok)
        {
            return;
        }
        self.display_brightness_request.remove(output);
        self.send_display_brightness(output, steps.saturating_mul(10));
    }

    /// Set one output's brightness to `percent`, from 0 to 100.
    ///
    /// The worker takes a step from the level it last read, so this sends the
    /// difference between the asked value and the last value asked for. With
    /// several steps in flight, they add up to the asked value instead of
    /// overshooting it.
    pub(in crate::ui) fn set_display_brightness(&mut self, output: &str, percent: u8) {
        if !self.shell_config.shell.show_brightness {
            return;
        }
        let Some(Ok(reading)) = self.display_brightness.get(output) else {
            return;
        };
        let target = percent.min(100);
        let base = self
            .display_brightness_request
            .get(output)
            .copied()
            .unwrap_or(reading.percent);
        let delta = i16::from(target) - i16::from(base);
        if delta != 0 {
            self.display_brightness_request
                .insert(output.to_owned(), target);
            self.send_display_brightness(output, delta as i8);
        }
    }

    /// Ask the brightness worker for a step on one output.
    fn send_display_brightness(&mut self, output: &str, delta: i8) {
        if let Some(worker) = &self.backlight_worker {
            let _ = worker.cmd_tx.send(
                crate::services::backlight_worker::BacklightCommand::AdjustOutput {
                    output: output.to_owned(),
                    delta,
                },
            );
        }
    }

    /// Apply every result the volume worker has published since the last poll.
    pub(in crate::ui) fn poll_volume_results(&mut self, cx: &mut Context<Self>) {
        let Some(worker) = &self.volume_worker else {
            return;
        };
        // Collect first, so the worker borrow ends before a result updates
        // the shell.
        let results: Vec<_> = std::iter::from_fn(|| worker.result_rx.try_recv().ok()).collect();
        for result in results {
            match result {
                crate::services::volume_worker::VolumeResult::Reading(reading) => {
                    self.apply_volume_reading(reading, false, cx);
                }
                crate::services::volume_worker::VolumeResult::Adjusted(reading) => {
                    self.apply_volume_reading(reading, true, cx);
                }
                // The volume indicator and Diagnostics show this state. The
                // worker reports it on every poll, so it never reaches the OSD.
                crate::services::volume_worker::VolumeResult::Unavailable(error) => {
                    let error = crate::Failure::from(error);
                    if self.volume_error.as_ref() == Some(&error) && self.volume_request.is_none() {
                        continue;
                    }
                    self.device_state.remove_volume("@DEFAULT_AUDIO_SINK@");
                    self.failure_history
                        .record("Read or adjust volume", error.clone());
                    self.volume_error = Some(error);
                    self.volume_request = None;
                    cx.notify();
                }
                // The backend's own output stays in Diagnostics.
                crate::services::volume_worker::VolumeResult::AdjustFailed(error) => {
                    self.volume_request = None;
                    self.osd
                        .fail(Mishap::Volume, &error, &mut self.failure_history);
                    cx.notify();
                }
            }
        }
    }

    /// Store one volume reading, and keep the slider's requested value in
    /// step with it.
    ///
    /// A plain reading that differs from the request means the level changed
    /// elsewhere, so the request is no longer a base for the next step. An
    /// adjusted reading that matches the request completes it.
    fn apply_volume_reading(
        &mut self,
        reading: crate::services::volume::VolumeReading,
        adjusted: bool,
        cx: &mut Context<Self>,
    ) {
        let pct = reading.percentage();
        let pending = self.volume_request;
        match (adjusted, self.volume_request) {
            (true, Some(pending)) if pending == pct => self.volume_request = None,
            (false, Some(pending)) if pending != pct => self.volume_request = None,
            _ => {}
        }
        let previous = self.device_state.volumes().next();
        let changed = previous
            .is_some_and(|volume| volume.volume != pct || volume.is_muted() != reading.muted);
        if !adjusted
            && !changed
            && previous.is_some()
            && pending == self.volume_request
            && self.volume_error.is_none()
        {
            return;
        }
        self.device_state
            .set_volume("@DEFAULT_AUDIO_SINK@".to_owned(), pct);
        self.device_state
            .set_muted("@DEFAULT_AUDIO_SINK@", reading.muted);
        if adjusted || changed {
            if reading.muted {
                self.osd.show("Volume muted");
            } else {
                self.osd.show_level("Volume", pct);
            }
        }
        self.volume_error = None;
        cx.notify();
    }

    pub fn adjust_volume(&mut self, delta: i8) {
        self.volume_request = None;
        self.send_volume(delta);
    }

    /// Ask the volume worker for a step.
    fn send_volume(&mut self, delta: i8) {
        if let Some(worker) = &self.volume_worker {
            if let Err(error) = worker
                .cmd_tx
                .send(crate::services::volume_worker::VolumeCommand::Adjust(delta))
            {
                self.failure_history
                    .record("Adjust volume", crate::Error::custom_from_err(error));
            }
        } else {
            self.failure_history.record(
                "Adjust volume",
                crate::Error::custom("the volume worker is not running"),
            );
        }
    }

    /// Set the volume to `percent`, from 0 to 100.
    ///
    /// The worker takes a step from the level it last read, so this sends the
    /// difference between the asked value and the last value asked for. With
    /// several steps in flight, they add up to the asked value instead of
    /// overshooting it.
    pub fn set_volume(&mut self, percent: u8) {
        let Some(current) = self
            .device_state()
            .volumes()
            .next()
            .map(|volume| volume.volume)
        else {
            return;
        };
        let target = percent.min(100);
        let base = self.volume_request.unwrap_or(current);
        let delta = i16::from(target) - i16::from(base);
        if delta != 0 {
            self.volume_request = Some(target);
            self.send_volume(delta as i8);
        }
    }

    /// Request a confirmed play or pause toggle for one player.
    pub fn media_play_pause(&mut self, player: String) {
        if let Some(worker) = &self.media_worker {
            if let Err(error) =
                worker
                    .cmd_tx
                    .send(crate::services::mpris_worker::MediaCommand::PlayPause(
                        player,
                    ))
            {
                self.failure_history.record(
                    "Control media playback",
                    crate::Error::custom_from_err(error),
                );
            }
        } else {
            self.failure_history.record(
                "Control media playback",
                crate::Error::custom("the media worker is not running"),
            );
        }
    }

    pub fn device_state(&self) -> &crate::services::device_state::DeviceServiceState {
        &self.device_state
    }

    pub(in crate::ui) fn toggle_keep_awake(&mut self, cx: &mut Context<Self>) {
        if self.keep_awake.take().is_some() {
            cx.notify();
            return;
        }
        if self.keep_awake_pending {
            return;
        }
        self.keep_awake_pending = true;
        let result = cx
            .background_executor()
            .spawn(async { crate::services::keep_awake::acquire() });
        cx.spawn(async move |shell, cx| {
            let result = result.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.keep_awake_pending = false;
                match result {
                    Ok(inhibitor) => shell.keep_awake = Some(inhibitor),
                    Err(error) => {
                        let error = crate::Error::from(error);
                        shell
                            .osd
                            .fail(Mishap::KeepAwake, &error, &mut shell.failure_history);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
