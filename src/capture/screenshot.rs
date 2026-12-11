//! Capture one frame of the exact requested compositor window.

use std::time::Duration;

use async_io::Timer;

use super::{CaptureController, CaptureOptions, CaptureStatus, frame::frame_to_png};
use crate::services::display_socket::DisplaySocket;
use crate::{Error, Result};

pub(crate) async fn window_png(
    address: u64,
    app_id: Option<String>,
    display: DisplaySocket,
) -> Result<Vec<u8>> {
    let (_controller, frames, statuses) = CaptureController::start(
        CaptureOptions {
            target_address: Some(address),
            target_app_id: app_id,
        },
        Some(display),
    )?;
    let frames = async move {
        loop {
            if let Ok(frame) = frames.try_recv() {
                return frame_to_png(&frame);
            }
            for status in statuses.try_iter() {
                match status {
                    CaptureStatus::Unavailable { reason } | CaptureStatus::Error(reason) => {
                        return Err(Error::custom_from_err(reason));
                    }
                    CaptureStatus::SourceClosed => return Err("The window closed".into()),
                    _ => {}
                }
            }
            Timer::after(Duration::from_millis(20)).await;
        }
    };
    futures_lite::future::race(frames, async {
        Timer::after(Duration::from_secs(5)).await;
        Err("The compositor did not provide a window frame".into())
    })
    .await
}
