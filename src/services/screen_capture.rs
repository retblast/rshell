//! Still screenshots from the shell display.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_io::Timer;
use async_process::{Command, Output};
use futures_lite::io::AsyncWriteExt;

use crate::domain::Window;
use crate::services::display_socket::DisplaySocket;
use crate::{Error, Result};

pub enum Target {
    Screen,
    Output(String),
    Window { address: u64, window: Window },
    Region,
}

pub struct Screenshot {
    pub saved: Option<PathBuf>,
    pub clipboard: Result<()>,
}

#[derive(Default)]
pub struct Tools {
    pub grim: bool,
    pub slurp: bool,
    pub recorder: bool,
    pub clipboard: bool,
}

pub async fn available_tools() -> Tools {
    let ((grim, slurp), (recorder, clipboard)) = futures_lite::future::zip(
        futures_lite::future::zip(executable("grim"), executable("slurp")),
        futures_lite::future::zip(executable("wf-recorder"), executable("wl-copy")),
    )
    .await;
    Tools {
        grim,
        slurp,
        recorder,
        clipboard,
    }
}

async fn executable(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;

    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    for directory in std::env::split_paths(&path) {
        if async_fs::metadata(directory.join(name))
            .await
            .is_ok_and(|entry| entry.is_file() && entry.permissions().mode() & 0o111 != 0)
        {
            return true;
        }
    }
    false
}

pub async fn screenshot(
    display: DisplaySocket,
    target: Target,
    cursor: bool,
    save: bool,
) -> Result<Option<Screenshot>> {
    let png = match target {
        Target::Window { address, window } => {
            crate::capture::window_png(address, window.app_id().map(str::to_owned), display.clone())
                .await?
        }
        target => {
            let mut command = display.capture_command("grim");
            if cursor {
                command.arg("-c");
            }
            match target {
                Target::Output(name) => {
                    command.args(["-o", &name]);
                }
                Target::Region => {
                    let Some(region) = select_region(&display).await? else {
                        return Ok(None);
                    };
                    command.args(["-g", &region]);
                }
                _ => {}
            }
            command.args(["-t", "png", "-"]);
            let result = output(command, "grim", Duration::from_secs(5)).await?;
            if !result.status.success() || !result.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(Error::custom(format!(
                    "grim did not produce a screenshot: {}",
                    String::from_utf8_lossy(&result.stderr).trim()
                )));
            }
            result.stdout
        }
    };
    let saved = if save {
        let path = new_path("PICTURES", "Pictures", "Screenshots", "png").await?;
        let mut file = async_fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await?;
        if let Err(error) = file.write_all(&png).await.and(file.flush().await) {
            drop(file);
            let _ = async_fs::remove_file(&path).await;
            return Err(error.into());
        }
        Some(path)
    } else {
        None
    };
    let clipboard = copy_png(&display, &png).await;
    Ok(Some(Screenshot { saved, clipboard }))
}

async fn copy_png(display: &DisplaySocket, png: &[u8]) -> Result<()> {
    use async_process::Stdio;

    let mut child = display
        .capture_command("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child
        .stdin
        .take()
        .ok_or("Could not open the clipboard pipe")?;
    let copied = async {
        input.write_all(png).await?;
        drop(input);
        let status = child.status().await?;
        if !status.success() {
            return Err(Error::custom(format!(
                "wl-copy did not claim the clipboard ({status})"
            )));
        }
        Ok(())
    };
    futures_lite::future::race(copied, async {
        Timer::after(Duration::from_secs(5)).await;
        Err(Error::custom("Copying the screenshot timed out"))
    })
    .await
}

async fn select_region(display: &DisplaySocket) -> Result<Option<String>> {
    let mut command = display.capture_command("slurp");
    command.args(["-f", "%x,%y %wx%h"]);
    let result = output(command, "slurp", Duration::from_secs(45)).await?;
    if !result.status.success() {
        if result.stderr.is_empty() {
            return Ok(None);
        }
        return Err(Error::custom(
            String::from_utf8_lossy(&result.stderr).trim(),
        ));
    }
    let geometry = String::from_utf8_lossy(&result.stdout);
    let geometry = geometry.trim();
    if !valid_geometry(geometry) {
        return Err("The region picker returned an invalid selection".into());
    }
    Ok(Some(geometry.to_owned()))
}

fn valid_geometry(value: &str) -> bool {
    let Some(((x, y), (width, height))) = value
        .split_once(' ')
        .and_then(|(point, size)| point.split_once(',').zip(size.split_once('x')))
    else {
        return false;
    };
    x.parse::<i32>().is_ok()
        && y.parse::<i32>().is_ok()
        && width.parse::<u32>().is_ok_and(|value| value > 0)
        && height.parse::<u32>().is_ok_and(|value| value > 0)
}

async fn output(mut command: Command, program: &str, timeout: Duration) -> Result<Output> {
    futures_lite::future::race(async { Ok(command.output().await?) }, async {
        Timer::after(timeout).await;
        Err(Error::custom(format!("{program} timed out")))
    })
    .await
}

async fn new_path(kind: &str, fallback: &str, folder: &str, extension: &str) -> Result<PathBuf> {
    let mut command = Command::new("xdg-user-dir");
    command.arg(kind).kill_on_drop(true);
    let base = output(command, "xdg-user-dir", Duration::from_secs(1))
        .await
        .ok()
        .filter(|result| result.status.success())
        .and_then(|result| String::from_utf8(result.stdout).ok())
        .map(|path| PathBuf::from(path.trim()))
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(fallback)))
        .ok_or("No directory for screen captures")?;
    let directory = base.join(folder);
    async_fs::create_dir_all(&directory).await?;
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(Error::custom_from_err)?;
    Ok(directory.join(format!("rshell-{}.{extension}", time.as_nanos())))
}

pub async fn record(
    display: DisplaySocket,
    output_name: Option<String>,
    stop: async_channel::Receiver<()>,
    started: async_channel::Sender<()>,
) -> Result<Option<PathBuf>> {
    use async_process::Stdio;
    use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

    let region = if output_name.is_none() {
        let region = futures_lite::future::race(select_region(&display), async {
            let _ = stop.recv().await;
            Ok(None)
        })
        .await?;
        let Some(region) = region else {
            return Ok(None);
        };
        Some(region)
    } else {
        None
    };
    let path = new_path("VIDEOS", "Videos", "Recordings", "mkv").await?;
    if !stop.is_empty() || stop.is_closed() {
        return Ok(None);
    }
    let mut command = display.capture_command("wf-recorder");
    command
        .arg("-f")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(output_name) = output_name {
        command.args(["-o", &output_name]);
    }
    if let Some(region) = region {
        command.args(["-g", &region]);
    }
    let mut child = command.spawn()?;
    let result: Result<_> = async {
        let id = i32::try_from(child.id())
            .ok()
            .and_then(Pid::from_raw)
            .ok_or("Invalid recorder process ID")?;
        let process = pidfd_open(id, PidfdFlags::empty())?;
        let _ = started.try_send(());
        let status = futures_lite::future::race(async { child.status().await.map(Some) }, async {
            let _ = stop.recv().await;
            Ok(None)
        })
        .await?;
        if let Some(status) = status {
            return Ok(status);
        }
        if let Err(error) = pidfd_send_signal(&process, Signal::INT)
            && error != rustix::io::Errno::SRCH
        {
            return Err(Error::custom_from_err(error));
        }
        futures_lite::future::race(async { Ok(child.status().await?) }, async {
            Timer::after(Duration::from_secs(8)).await;
            Err(Error::custom("The recorder did not finish saving"))
        })
        .await
    }
    .await;
    drop(child);
    let status = match result {
        Ok(status) => status,
        Err(error) => {
            let _ = async_fs::remove_file(&path).await;
            return Err(error);
        }
    };
    if !status.success()
        || !async_fs::metadata(&path)
            .await
            .is_ok_and(|file| file.len() > 0)
    {
        let _ = async_fs::remove_file(&path).await;
        return Err(Error::custom(format!(
            "wf-recorder did not save a recording ({status})"
        )));
    }
    Ok(Some(path))
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_services_screen_capture_valid_geometry_accepts_negative_output_coordinates()
    -> Result<()> {
        // -- Exec & Check
        for value in ["0,0 640x480", "-1920,-80 1280x720"] {
            assert!(valid_geometry(value));
        }
        for value in ["", "0,0 0x480", "0,0 -2x480", "0,0 5x5 extra", "-o DP-1"] {
            assert!(!valid_geometry(value));
        }
        Ok(())
    }
}

// endregion: --- Tests
