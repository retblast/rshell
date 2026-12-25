//! Minimal IPC client for `rshell` GPG/SSH pinentry and OpenSSH askpass.
//!
//! Links only `std`, `serde`, and `serde_json` so `gpg-agent` and `ssh` do not
//! spawn the full GPUI/Vulkan/Wayland/D-Bus `rshell` binary.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{Ordering, compiler_fence};
use std::time::Duration;

use serde::{Deserialize, Serialize};

const PROTOCOL_VERSION: u16 = 1;
const MAX_MESSAGE_SIZE: usize = 64 * 1024;
const ASSUAN_CANCELLED: &str = "ERR 83886179 Operation cancelled <Pinentry>";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
struct PinentryRequest {
    title: Option<String>,
    description: Option<String>,
    prompt: Option<String>,
    error: Option<String>,
    ok_label: Option<String>,
    cancel_label: Option<String>,
    keyinfo: Option<String>,
}

fn zero_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: `byte` is a valid, uniquely borrowed byte within `bytes`.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

fn zero_string(value: &mut String) {
    // SAFETY: Overwriting UTF-8 bytes with ASCII zero (0x00) preserves valid UTF-8.
    zero_bytes(unsafe { value.as_bytes_mut() });
    value.clear();
}

fn socket_path() -> io::Result<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
    Ok(PathBuf::from(runtime).join("rshell.sock"))
}

fn encode_frame(payload: &[u8]) -> io::Result<Vec<u8>> {
    let total_len = payload
        .len()
        .checked_add(2)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "message too large"))?;
    if total_len > MAX_MESSAGE_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message exceeds MAX_MESSAGE_SIZE",
        ));
    }
    let mut frame = Vec::with_capacity(4 + total_len);
    frame.extend_from_slice(&(total_len as u32).to_le_bytes());
    frame.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}

fn decode_reply(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_MESSAGE_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "reply exceeds MAX_MESSAGE_SIZE",
        ));
    }
    let mut body = vec![0u8; len];
    let res = stream.read_exact(&mut body);
    if res.is_err() {
        zero_bytes(&mut body);
        res?;
    }
    if body.len() >= 2 {
        let version = u16::from_le_bytes([body[0], body[1]]);
        if version != PROTOCOL_VERSION {
            zero_bytes(&mut body);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected rshell protocol version",
            ));
        }
        let payload = body[2..].to_vec();
        zero_bytes(&mut body);
        Ok(payload)
    } else {
        zero_bytes(&mut body);
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated rshell protocol reply",
        ))
    }
}

fn send_command(command: &str) -> io::Result<Vec<u8>> {
    let mut stream = UnixStream::connect(socket_path()?)?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let frame = encode_frame(command.as_bytes())?;
    stream.write_all(&frame)?;
    stream.flush()?;
    decode_reply(&mut stream)
}

fn assuan_unescape(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn assuan_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            _ => out.push(ch),
        }
    }
    out
}

fn handle_line(
    state: &mut PinentryRequest,
    raw_line: &str,
    request_pin: &mut impl FnMut(&PinentryRequest) -> io::Result<String>,
) -> (Option<String>, bool) {
    let line = raw_line.trim_end_matches(['\r', '\n']);
    let (cmd, arg) = match line.split_once(' ') {
        Some((cmd, arg)) => (cmd, arg),
        None => (line, ""),
    };

    match cmd.to_ascii_uppercase().as_str() {
        "" | "#" => (None, false),
        "SETTITLE" => {
            state.title = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "SETDESC" => {
            state.description = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "SETPROMPT" => {
            state.prompt = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "SETERROR" => {
            state.error = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "SETOK" => {
            state.ok_label = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "SETCANCEL" => {
            state.cancel_label = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "SETKEYINFO" => {
            state.keyinfo = Some(assuan_unescape(arg));
            (Some("OK".to_owned()), false)
        }
        "RESET" => {
            *state = PinentryRequest::default();
            (Some("OK".to_owned()), false)
        }
        "GETINFO" => {
            let reply = match arg {
                "pid" => format!("D {}\nOK", std::process::id()),
                "flavor" => "D rshell-pinentry\nOK".to_owned(),
                "version" => format!("D {}\nOK", env!("CARGO_PKG_VERSION")),
                _ => "OK".to_owned(),
            };
            (Some(reply), false)
        }
        "GETPIN" => match request_pin(state) {
            Ok(mut pin) => {
                let mut escaped = assuan_escape(&pin);
                zero_string(&mut pin);
                let reply = format!("D {escaped}\nOK");
                zero_string(&mut escaped);
                (Some(reply), false)
            }
            Err(_) => (Some(ASSUAN_CANCELLED.to_owned()), false),
        },
        "CONFIRM" => (Some(ASSUAN_CANCELLED.to_owned()), false),
        "BYE" => (Some("OK closing connection".to_owned()), true),
        "OPTION" | "SETNOTOK" | "SETQUALITYBAR" | "SETREPEAT" | "SETREPEATERROR" | "SETGENPIN"
        | "SETGENPIN_TT" | "SETONESHOT" => (Some("OK".to_owned()), false),
        _ => (Some("ERR 536871187 Unknown IPC command".to_owned()), false),
    }
}

fn write_line(stdout: &mut impl Write, line: &str) -> io::Result<()> {
    stdout.write_all(line.as_bytes())?;
    stdout.write_all(b"\n")?;
    stdout.flush()
}

fn run_askpass(prompt: &str) -> ExitCode {
    let command = format!("auth-askpass:{prompt}");
    let mut bytes = match send_command(&command) {
        Ok(bytes) => bytes,
        Err(_) => return ExitCode::from(1),
    };
    if bytes.starts_with(b"error:") {
        zero_bytes(&mut bytes);
        return ExitCode::from(1);
    }
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    let write_res = handle
        .write_all(&bytes)
        .and_then(|()| {
            if bytes.ends_with(b"\n") {
                Ok(())
            } else {
                handle.write_all(b"\n")
            }
        })
        .and_then(|()| handle.flush());
    zero_bytes(&mut bytes);
    if write_res.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn run_pinentry() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    if write_line(&mut out, "OK Pleased to meet you").is_err() {
        return ExitCode::from(1);
    }

    let mut state = PinentryRequest::default();
    let mut line = String::new();
    loop {
        line.clear();
        match stdin.read_line(&mut line) {
            Ok(0) => return ExitCode::SUCCESS,
            Ok(_) => {}
            Err(_) => return ExitCode::from(1),
        }
        let (reply, done) = handle_line(&mut state, &line, &mut |req| {
            let payload = serde_json::to_string(req)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
            let command = format!("auth-pinentry:{payload}");
            let mut bytes = send_command(&command)?;
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            zero_bytes(&mut bytes);
            if text.starts_with("error:") {
                let err = io::Error::new(io::ErrorKind::PermissionDenied, text.clone());
                zero_string(&mut text);
                return Err(err);
            }
            Ok(text)
        });
        if let Some(mut text) = reply {
            let res = write_line(&mut out, &text);
            zero_string(&mut text);
            if res.is_err() {
                return ExitCode::from(1);
            }
        }
        if done {
            return ExitCode::SUCCESS;
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--ssh-askpass") {
        let prompt = args
            .next()
            .unwrap_or_else(|| "Enter passphrase:".to_owned());
        return run_askpass(&prompt);
    }
    run_pinentry()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rshell_pinentry_frame_roundtrip() -> io::Result<()> {
        let frame = encode_frame(b"ping")?;
        assert_eq!(frame, b"\x06\0\0\0\x01\0ping");
        let mut cursor = io::Cursor::new(frame);
        let decoded = decode_reply(&mut cursor)?;
        assert_eq!(decoded, b"ping");
        Ok(())
    }

    #[test]
    fn test_rshell_pinentry_decode_reply_rejects_bad_version_and_truncation() {
        let bad_version = [0x04, 0x00, 0x00, 0x00, 0x02, 0x00, b'o', b'k'];
        assert!(decode_reply(&mut io::Cursor::new(bad_version)).is_err());

        let truncated = [0x01, 0x00, 0x00, 0x00, 0x01];
        assert!(decode_reply(&mut io::Cursor::new(truncated)).is_err());
    }

    #[test]
    fn test_rshell_pinentry_assuan_escape_utf8_roundtrip() {
        let raw = "café-日本語-100%\n\r";
        let escaped = assuan_escape(raw);
        assert!(!escaped.contains('\n'));
        assert!(!escaped.contains('\r'));
        assert_eq!(assuan_unescape(&escaped), raw);
    }

    #[test]
    fn test_rshell_pinentry_handles_getpin_and_cancel() {
        let mut state = PinentryRequest::default();
        let (reply, _) = handle_line(&mut state, "SETKEYINFO s/DEAD", &mut |_| {
            Ok("unused".to_owned())
        });
        assert_eq!(reply.as_deref(), Some("OK"));

        let (reply, _) = handle_line(&mut state, "GETPIN", &mut |req| {
            assert_eq!(req.keyinfo.as_deref(), Some("s/DEAD"));
            Ok("p@ss%word\n".to_owned())
        });
        assert_eq!(reply.as_deref(), Some("D p@ss%25word%0A\nOK"));

        let (reply, _) = handle_line(&mut state, "GETPIN", &mut |_| {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "cancelled"))
        });
        assert_eq!(reply.as_deref(), Some(ASSUAN_CANCELLED));
    }
}
