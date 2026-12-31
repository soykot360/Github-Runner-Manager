//! GitHub Runner Manager for the desktop: the window around the interface, and the backend behind it.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod app;
mod login;
mod notify;
mod page;
mod single;
mod system;
#[cfg(target_os = "linux")]
mod tray;

use anyhow::{Result, bail};
use ghrunner_backend::serve_remote;
use ghrunner_core::platform::VERSION;
use ghrunner_core::{appupdate, runners};
use std::process::ExitCode;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

/// Starts the app without opening its window, as at login.
const BACKGROUND: &str = "--background";
const NAME: &str = "GitHub Runner Manager";
#[cfg(not(target_os = "macos"))]
const ID: &str = "io.github.soykot360.GitHubRunnerManager";

fn run() -> Result<()> {
    let given: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = given.iter().map(|arg| arg.to_string_lossy()).collect();
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    let runtime = Runtime::new()?;
    match args[..] {
        ["--version"] => {
            println!("{VERSION}");
            return Ok(());
        }
        ["--system-update", channel, version, source, digest] => {
            return runtime.block_on(appupdate::run_system_update(&CancellationToken::new(), VERSION, channel, "desktop", version, source, digest));
        }
        // A sudo rule may allow this with any arguments: never open the window as root.
        ["--system-update", ..] => bail!("invalid system update request"),
        // The privileged runner helper: started through pkexec or the macOS administrator prompt, it serves one typed
        // request and exits.
        ["--runner-helper", "--socket", socket] => return runtime.block_on(runners::serve(&CancellationToken::new(), socket)),
        // What the system keeps running while a runner is limited to websites.
        ["--filter"] => return runtime.block_on(runners::filter(&CancellationToken::new())),
        // What the system starts every hour for scheduled cleaning and backups.
        ["--maintain"] => return runtime.block_on(runners::maintain(&CancellationToken::new())),
        _ => {}
    }
    runners::set_helper_command(|exe, socket| vec![exe.into(), "--runner-helper".into(), "--socket".into(), socket.into()]);
    if args == ["--remote"] {
        // Another computer's app, over its SSH session.
        return runtime.block_on(serve_remote(&CancellationToken::new(), "desktop", tokio::io::stdin(), std::io::stdout()));
    }
    appupdate::wait_for_replaced(&given);
    app::launch(runtime, args.contains(&BACKGROUND))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
