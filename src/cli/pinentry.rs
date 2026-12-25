//! Assuan pinentry helper (`rshell --pinentry`) for GPG and SSH key signing.
//!
//! `gpg-agent` invokes this mode as its `pinentry-program` for both GPG
//! signing/decryption and `enable-ssh-support` SSH key signing.

use std::process::ExitCode;

use super::{client, print};
use crate::Result;
use crate::services::auth_prompt::{PinentryRequest, zero_bytes, zero_string};

const ASSUAN_CANCELLED: &str = "ERR 83886179 Operation cancelled <Pinentry>";

/// Decodes Assuan `%XX` percent-escaped text.
pub(super) fn assuan_unescape(input: &str) -> String {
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

/// Percent-escapes bytes that cannot appear literally on an Assuan `D ` line
/// while preserving valid UTF-8 characters.
pub(super) fn assuan_escape(input: &str) -> String {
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

/// Processes one Assuan command line and returns `(optional_reply, done)`.
pub(super) fn handle_line(
    state: &mut PinentryRequest,
    raw_line: &str,
    request_pin: &mut impl FnMut(&PinentryRequest) -> Result<String>,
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
                "flavor" => "D rshell\nOK".to_owned(),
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

/// Runs the Assuan pinentry loop over stdin/stdout until `BYE` or EOF.
pub(super) fn run() -> ExitCode {
    print::pinentry_line("OK Pleased to meet you");
    let stdin = std::io::stdin();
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
            let payload = serde_json::to_string(req)?;
            let command = format!("auth-pinentry:{payload}");
            let mut bytes = client::send(&command)?;
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            zero_bytes(&mut bytes);
            bytes.clear();
            if text.starts_with("error:") {
                let err = crate::Error::custom(text.clone());
                zero_string(&mut text);
                return Err(err);
            }
            Ok(text)
        });
        if let Some(mut text) = reply {
            print::pinentry_line(&text);
            zero_string(&mut text);
        }
        if done {
            return ExitCode::SUCCESS;
        }
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_pinentry_assuan_escape_and_unescape_roundtrip() {
        let raw = "line 1\nline 2\r100% done";
        let escaped = assuan_escape(raw);
        assert!(!escaped.contains('\n'));
        assert!(!escaped.contains('\r'));
        assert_eq!(assuan_unescape(&escaped), raw);

        let utf8 = "café-日本語-🔐-100%\n";
        let escaped_utf8 = assuan_escape(utf8);
        assert!(!escaped_utf8.contains('\n'));
        assert_eq!(assuan_unescape(&escaped_utf8), utf8);
    }

    #[test]
    fn test_cli_pinentry_handles_metadata_getpin_and_bye() -> Result<()> {
        let mut state = PinentryRequest::default();
        let (reply, done) =
            handle_line(&mut state, "SETDESC Sign%20commit%0AKey%20ABC", &mut |_| {
                Ok("unused".to_owned())
            });
        assert_eq!(reply.as_deref(), Some("OK"));
        assert!(!done);
        assert_eq!(state.description.as_deref(), Some("Sign commit\nKey ABC"));

        let (reply, _) = handle_line(&mut state, "SETPROMPT Passphrase:", &mut |_| {
            Ok("unused".to_owned())
        });
        assert_eq!(reply.as_deref(), Some("OK"));

        let (reply, _) = handle_line(&mut state, "SETKEYINFO n/ABCDEF", &mut |_| {
            Ok("unused".to_owned())
        });
        assert_eq!(reply.as_deref(), Some("OK"));

        let (reply, _) = handle_line(&mut state, "GETPIN", &mut |req| {
            assert_eq!(req.keyinfo.as_deref(), Some("n/ABCDEF"));
            Ok("s3cr%et\n".to_owned())
        });
        assert_eq!(reply.as_deref(), Some("D s3cr%25et%0A\nOK"));

        let (reply, done) = handle_line(&mut state, "BYE", &mut |_| Ok("unused".to_owned()));
        assert_eq!(reply.as_deref(), Some("OK closing connection"));
        assert!(done);
        Ok(())
    }

    #[test]
    fn test_cli_pinentry_cancel_returns_assuan_cancelled_error() {
        let mut state = PinentryRequest::default();
        let (reply, done) = handle_line(&mut state, "GETPIN", &mut |_| {
            Err(crate::Error::custom("error: cancelled"))
        });
        assert_eq!(reply.as_deref(), Some(ASSUAN_CANCELLED));
        assert!(!done);
    }
}

// endregion: --- Tests
