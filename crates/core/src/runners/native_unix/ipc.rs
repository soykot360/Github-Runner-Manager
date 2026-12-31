//! Starts the privileged helper and talks to it over a private Unix socket.
use super::{executable, privileged};
use crate::runners::Progress;
use crate::runners::ipc::{HelperRequest, HelperResult, dispatch_here, exchange, helper_command, serve_connection, unattended, UNATTENDED_REFUSED};
use crate::runners::paths::{dir, exists, is_clean};
use crate::task::Cancelled;
use anyhow::{Context, Result, bail};
use nix::unistd::Uid;
use std::io::IsTerminal;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// Runs a privileged operation. Without root it asks the operating system to
/// authorize the helper, then talks to it over a private Unix socket whose
/// peer must be root.
pub async fn call(cancel: &CancellationToken, request: HelperRequest, progress: Progress<'_>) -> Result<HelperResult> {
    if privileged() {
        let owner = std::env::var("SUDO_UID").ok().and_then(|id| id.parse().ok()).unwrap_or(0);
        return dispatch_here(cancel, request, owner, progress).await;
    }
    let program = executable()?;
    trusted_executable(&program, Uid::current().as_raw())?;
    let program = program.to_str().context("this program's path is not valid text")?;
    let folder = tempfile::Builder::new().prefix("ghrunner-helper-").permissions(PermissionsExt::from_mode(0o700)).tempdir()?;
    let socket = folder.path().join("s");
    let listener = UnixListener::bind(&socket)?;
    let args = helper_command(program, socket.to_str().context("the temporary folder is not valid text")?);
    let mut helper = elevate(&args)?;
    helper.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    let mut helper = helper.spawn().context("could not ask for administrator authorization")?;
    let connection = tokio::select! {
        accepted = listener.accept() => accepted?.0,
        ended = helper.wait() => {
            if unattended() {
                bail!(UNATTENDED_REFUSED);
            }
            bail!("administrator authorization was cancelled or failed: {}", ended.map_or_else(|e| e.to_string(), |s| s.to_string()));
        }
        () = cancel.cancelled() => bail!(Cancelled),
        () = tokio::time::sleep(Duration::from_secs(600)) => bail!("timed out waiting for administrator authorization"),
    };
    if !connection.peer_cred().is_ok_and(|peer| peer.uid() == 0) {
        bail!("the helper connection did not come from the administrator process; nothing was changed");
    }
    let result = exchange(cancel, connection, request, progress).await;
    let _ = helper.wait().await; // after a cancellation it still finishes its record
    result
}

fn elevate(args: &[String]) -> Result<Command> {
    let run = |program: &str, before: &[&str]| {
        let mut command = Command::new(program);
        command.args(before).args(args);
        command
    };
    if unattended() {
        return Ok(run("/usr/bin/sudo", &["-n", "--"]));
    }
    if std::io::stdin().is_terminal() {
        // -k: ask every time and never reuse or extend sudo's cached authorization.
        return Ok(run("/usr/bin/sudo", &["-k", "--"]));
    }
    if cfg!(target_os = "linux") {
        if !exists("/usr/bin/pkexec") {
            bail!("this needs administrator rights: install polkit (pkexec) or run the command in a terminal");
        }
        return Ok(run("/usr/bin/pkexec", &[]));
    }
    let script = format!(
        "do shell script {} with prompt {} with administrator privileges",
        apple_script_string(&shell_quote(args)),
        apple_script_string("GitHub Runner Manager needs to change runner services, users or folder access.")
    );
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", &script]);
    Ok(command)
}

pub(in crate::runners) fn shell_quote(args: &[String]) -> String {
    args.iter().map(|a| format!("'{}'", a.replace('\'', r"'\''"))).collect::<Vec<_>>().join(" ")
}

pub(in crate::runners) fn apple_script_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
}

/// The helper entry point. It runs as root, connects to the caller's socket,
/// checks both identities and handles exactly one request.
pub async fn serve(cancel: &CancellationToken, socket: &str) -> Result<()> {
    if !privileged() {
        bail!("the runner helper must be started through administrator authorization");
    }
    let owner = socket_owner(socket)?;
    trusted_executable(&executable()?, owner)?;
    for name in ["PKEXEC_UID", "SUDO_UID"] {
        if std::env::var_os(name).is_some_and(|v| !v.is_empty() && v != *owner.to_string()) {
            bail!("the authorizing user does not own the request socket");
        }
    }
    let connection = tokio::time::timeout(Duration::from_secs(10), UnixStream::connect(socket)).await.context("the request socket does not answer")??;
    if !connection.peer_cred().is_ok_and(|peer| peer.uid() == owner) {
        bail!("the request socket is not served by its owner");
    }
    serve_connection(cancel, connection, owner.into()).await
}

pub(in crate::runners) fn socket_owner(socket: &str) -> Result<u32> {
    if !is_clean(socket) {
        bail!("invalid helper socket path");
    }
    let folder = std::fs::symlink_metadata(dir(socket)).ok().filter(|i| i.is_dir() && i.mode() & 0o077 == 0);
    let folder = folder.context("the helper socket must be in a private folder")?;
    let info = std::fs::symlink_metadata(socket).ok().filter(|i| i.file_type().is_socket()).context("the helper socket is missing")?;
    if info.uid() == 0 || folder.uid() != info.uid() {
        bail!("the helper socket has an unexpected owner");
    }
    Ok(info.uid())
}

/// Refuses administrator authorization for a program another account could
/// replace: the file and every folder above it must belong to root (on macOS,
/// also to the person asking) and not be writable by others. It runs before
/// asking and again in the helper. Code running as that same person can still
/// replace a copy they own; see the threat model.
pub(in crate::runners) fn trusted_executable(program: &Path, user: u32) -> Result<()> {
    let mac = cfg!(target_os = "macos");
    for path in program.ancestors() {
        let info = fs_err::metadata(path)?;
        let owner = info.uid() == 0 || (mac && info.uid() == user);
        let group = info.mode() & 0o020 != 0 && !(mac && info.gid() == 80); // /Applications is admin-writable
        let sticky = info.is_dir() && info.mode() & 0o1000 != 0;
        if !owner || (!sticky && (group || info.mode() & 0o002 != 0)) {
            bail!(
                "refusing administrator authorization for {}: {} could be replaced by another account. Install the app where only administrators can change it",
                program.display(),
                path.display()
            );
        }
    }
    Ok(())
}
