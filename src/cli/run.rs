//! Runs the command line and decides the exit status.

use std::process::ExitCode;

use super::{
    args::{Args, RunMode},
    client, launch, print,
};
use crate::logging;

/// The status when a command or a run mode failed.
const FAILED: u8 = 1;

/// The status when the command line could not be read.
const USAGE: u8 = 2;

/// Runs `rshell` with the arguments that follow the program name.
///
/// The status is 0 on success, 1 when a command or a run mode failed, and 2
/// when the command line could not be read. A shell that loses its display
/// connection also ends with 1, but from `logging::DisplayWatch`, which exits
/// the process without returning here.
pub fn run(args: impl Iterator<Item = String>) -> ExitCode {
    logging::init();
    let mut args = args.peekable();
    if args.peek().is_some_and(|arg| arg == "--pinentry") {
        args.next();
        if args.next().is_some() {
            print::usage_error(&crate::Error::custom(
                "rshell: --pinentry must be used alone",
            ));
            return ExitCode::from(USAGE);
        }
        return super::pinentry::run();
    }
    if args.peek().is_some_and(|arg| arg == "--replace") {
        args.next();
        if args.next().is_some() {
            print::usage_error(&crate::Error::custom(
                "rshell: --replace must be used alone",
            ));
            return ExitCode::from(USAGE);
        }
        match async_io::block_on(super::replace::run()) {
            Ok(true) => return ExitCode::SUCCESS,
            Ok(false) => {}
            Err(error) => {
                print::command_error(&error);
                return ExitCode::from(FAILED);
            }
        }
    }

    let args = match Args::parse(args) {
        Ok(args) => args,
        Err(error) => {
            print::usage_error(&error);
            return ExitCode::from(USAGE);
        }
    };

    // CLI commands: exit before GPUI starts.
    if let Some(command) = &args.command {
        return match client::send(command) {
            Ok(reply) if command.starts_with("auth-askpass:") && reply.starts_with(b"error:") => {
                ExitCode::from(FAILED)
            }
            Ok(reply) => {
                print::command_reply(&reply);
                ExitCode::SUCCESS
            }
            Err(error) => {
                print::command_error(&error);
                ExitCode::from(FAILED)
            }
        };
    }

    let mode = args.mode;
    let outcome = launch::launch(args);

    if outcome.layer_shell_failed || outcome.greeter_failed {
        return ExitCode::from(FAILED);
    }

    if mode == RunMode::CaptureTest && (outcome.capture_failed || !outcome.capture_received_frame) {
        print::capture_test_no_frame();
        return ExitCode::from(FAILED);
    }

    if mode == RunMode::SmokeTest {
        print::smoke_test_returned();
    }

    ExitCode::SUCCESS
}
