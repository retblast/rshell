//! Start a candidate while the previous shell still owns its socket.
use crate::services::command_server::{CommandMessage, socket_path, write_message};
use crate::{Error, Result};
use async_io::{Async, Timer};
use async_process::{Child, Command};
use futures_lite::{
    future,
    io::{AsyncReadExt, AsyncWriteExt},
};
use rustix::{
    fs::{FlockOperation, Mode, OFlags, flock, open},
    net::{SendFlags, send, sockopt::socket_peercred},
    process::{Pid, PidfdFlags, Signal, geteuid, pidfd_open, pidfd_send_signal},
};
use std::{
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    process::Stdio,
    time::Duration,
};

const PARENT: &str = "RSHELL_HANDOFF_PARENT";

pub(crate) fn bar_ready() {
    if std::env::var(PARENT)
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .is_some_and(|id| {
            rustix::process::getppid().is_some_and(|pid| pid.as_raw_nonzero().get() as u32 == id)
        })
    {
        let _ = send(
            std::io::stdin(),
            b"B",
            SendFlags::DONTWAIT | SendFlags::NOSIGNAL,
        );
    }
}

async fn bounded<T>(seconds: u64, op: impl Future<Output = Result<T>>) -> Result<T> {
    future::race(op, async {
        Timer::after(Duration::from_secs(seconds)).await;
        Err(Error::custom("Shell handoff timed out"))
    })
    .await
}

async fn owner() -> Result<Option<Pid>> {
    let mut stream = match Async::<UnixStream>::connect(socket_path()).await {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    let peer = socket_peercred(stream.get_ref())?;
    if peer.uid != geteuid() {
        return Err(Error::custom("Unexpected shell socket owner"));
    }
    let mut request = Vec::new();
    write_message(&mut request, &CommandMessage::new(1, b"ping"))?;
    stream.write_all(&request).await?;
    let mut reply = [0; 10];
    stream.read_exact(&mut reply).await?;
    if &reply != b"\x06\0\0\0\x01\0pong" {
        return Err(Error::custom("Invalid shell reply"));
    }
    Ok(Some(peer.pid))
}

async fn serving(child: &mut Child) -> Result<()> {
    loop {
        if child.try_status()?.is_some() {
            return Err(Error::custom("Shell exited before taking the socket"));
        }
        match owner().await {
            Ok(Some(pid)) if pid.as_raw_nonzero().get() as u32 == child.id() => return Ok(()),
            Ok(_) => {}
            // The incumbent can exit after accept but before its ping reply.
            Err(Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) => {}
            Err(error) => return Err(error),
        }
        Timer::after(Duration::from_millis(100)).await;
    }
}

// Keep the shell alive when the launching job ends.
fn shell_command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new(path);
    command.process_group(0);
    command.into()
}

async fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.status().await;
}

// Return false to continue normal startup when no shell is running.
pub(super) async fn run() -> Result<bool> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("Missing XDG_RUNTIME_DIR")?;
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("Missing WAYLAND_DISPLAY")?;
    let lock = open(
        socket_path().with_extension("replace"),
        OFlags::CREATE | OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::RUSR | Mode::WUSR,
    )?;
    flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
    let Some(pid) = bounded(3, owner()).await? else {
        return Ok(false);
    };
    let handle = pidfd_open(pid, PidfdFlags::empty())?;
    let base = format!("/proc/{}", pid.as_raw_nonzero());
    let executable = format!("{base}/exe");
    let name = async_fs::read_link(&executable).await?;
    let env = async_fs::read(format!("{base}/environ")).await?;
    if !matches!(
        name.file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.trim_end_matches(" (deleted)")),
        Some("rshell" | ".rshell-wrapped")
    ) || ![
        (b"WAYLAND_DISPLAY=".as_slice(), display),
        (b"XDG_RUNTIME_DIR=".as_slice(), runtime),
    ]
    .iter()
    .all(|(key, val)| {
        env.split(|b| *b == 0)
            .any(|item| item.strip_prefix(*key) == Some(val.as_bytes()))
    }) {
        return Err(Error::custom(
            "Socket does not belong to RShell on this display",
        ));
    }
    drop(env);
    let backup = open(executable, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())?;
    let (mut ready, channel) = Async::<UnixStream>::pair()?;
    let mut candidate = shell_command(std::env::current_exe()?)
        .stdin(Stdio::from(OwnedFd::from(channel.into_inner()?)))
        .env(PARENT, std::process::id().to_string())
        .spawn()?;
    let handoff = bounded(12, async {
        let mut marker = [0];
        ready.read_exact(&mut marker).await?;
        if marker != *b"B" || owner().await? != Some(pid) || candidate.try_status()?.is_some() {
            return Err(Error::custom("Shell changed during startup"));
        }
        pidfd_send_signal(&handle, Signal::TERM)?;
        Ok(())
    })
    .await;
    if let Err(error) = handoff {
        stop(&mut candidate).await;
        return Err(error);
    }
    if let Err(error) = bounded(6, serving(&mut candidate)).await {
        stop(&mut candidate).await;
        use std::os::fd::AsRawFd;
        let mut previous = shell_command(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            backup.as_raw_fd()
        ))
        .spawn()?;
        bounded(8, serving(&mut previous)).await.map_err(|e| {
            Error::custom(format!(
                "Replacement failed ({error}). Recovery failed ({e})"
            ))
        })?;
        return Err(Error::custom(format!(
            "Previous shell restored after replacement failed ({error})"
        )));
    }
    Ok(true)
}
