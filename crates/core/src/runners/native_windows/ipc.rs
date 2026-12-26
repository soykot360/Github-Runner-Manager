//! Starts the elevated helper and talks to it over a named pipe.
use super::acl::{Descriptor, WRITE_FILE, WRITE_FOLDER_ABOVE, WRITE_OWN_FOLDER, replaceable_by};
use super::winapi::{check, current_sid, last_error, open_process, owned, process_image, process_user, wide};
use super::{HELPER_OWNER, current_owner, privileged, same_path};
use crate::runners::Progress;
use crate::runners::ipc::{HelperRequest, HelperResult, UNATTENDED_REFUSED, dispatch_here, exchange, helper_command, serve_connection, unattended};
use crate::runners::paths::resolve;
use crate::task::Cancelled;
use anyhow::{Context, Result, bail};
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::time::Duration;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, WAIT_TIMEOUT};
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows_sys::Win32::System::Threading::{GetProcessId, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

const PIPE: &str = r"\\.\pipe\ghrunner-helper-";

/// Whether name is one this program gives its pipes.
pub(in crate::runners) fn pipe_name(name: &str) -> bool {
    name.strip_prefix(PIPE).is_some_and(|id| id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A new pipe for one helper, which only this account and elevated
/// administrators can open.
pub(in crate::runners) fn helper_pipe() -> Result<(String, NamedPipeServer)> {
    let name = format!("{PIPE}{}", uuid::Uuid::new_v4().simple());
    let descriptor = Descriptor::parse(&format!("D:P(A;;GA;;;{})(A;;GA;;;BA)(A;;GA;;;SY)", current_sid()?))?;
    let mut access = descriptor.attributes();
    let mut options = ServerOptions::new();
    options.first_pipe_instance(true).max_instances(1);
    // SAFETY: the attributes and their descriptor outlive the call.
    let pipe = unsafe { options.create_with_security_attributes_raw(&name, (&raw mut access).cast()) }?;
    Ok((name, pipe))
}

fn executable() -> Result<String> {
    let program = std::env::current_exe()?;
    Ok(resolve(program.to_str().context("this program's path is not valid text")?)?)
}

/// Runs a privileged operation. Without administrator rights it asks UAC to
/// start this program as the helper, then talks to it over a pipe, and only
/// after checking that the other end is the very process UAC started.
pub async fn call(cancel: &CancellationToken, request: HelperRequest, progress: Progress<'_>) -> Result<HelperResult> {
    if privileged() {
        return dispatch_here(cancel, request, current_owner(), progress).await;
    }
    if unattended() {
        bail!(UNATTENDED_REFUSED); // nobody is there to answer UAC
    }
    let program = executable()?;
    trusted_executable(&program, &current_sid()?)?;
    let (name, pipe) = helper_pipe()?;
    let args = helper_command(&program, &name);
    let helper = tokio::task::spawn_blocking(move || run_elevated(&program, &args[1..])).await??;
    let refused = "administrator authorization was cancelled or failed; nothing was changed";
    tokio::select! {
        connected = pipe.connect() => connected?,
        ended = end_of(&helper) => {
            ended?;
            bail!(refused);
        }
        () = cancel.cancelled() => bail!(Cancelled), // without the pipe the helper changes nothing
        () = tokio::time::sleep(Duration::from_secs(600)) => bail!("timed out waiting for administrator authorization"),
    }
    let mut client = 0;
    // SAFETY: both handles are open, and client receives the answer.
    let same = unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut client) != 0 && client == GetProcessId(helper.as_raw_handle()) };
    if !same {
        bail!("the helper connection did not come from the authorized process; nothing was changed");
    }
    // This program may not end an elevated one, and ending it could leave a
    // change half done: closing the pipe asks the helper to stop before its
    // next step, and it still finishes its record.
    let result = exchange(cancel, pipe, request, progress).await;
    let _ = end_of(&helper).await;
    result
}

/// Waits until a process ends.
async fn end_of(process: &OwnedHandle) -> io::Result<()> {
    // SAFETY: the handle is open.
    while unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_TIMEOUT {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Asks UAC to start a program as administrator. The arguments are this
/// program's own flags and a pipe name, which need no quoting.
fn run_elevated(program: &str, args: &[String]) -> Result<OwnedHandle> {
    if args.iter().any(|a| a.is_empty() || a.contains([' ', '\t', '"'])) {
        bail!("the helper's arguments would be split");
    }
    let (verb, file, parameters) = (wide("runas"), wide(program), wide(&args.join(" ")));
    let mut start = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // SAFETY: the texts outlive the call, and the process handle is ours.
    unsafe {
        if ShellExecuteExW(&mut start) == 0 {
            if last_error() == ERROR_CANCELLED {
                bail!("administrator authorization was cancelled; nothing was changed");
            }
            return Err(io::Error::last_os_error()).context("could not ask for administrator authorization");
        }
        Ok(owned(start.hProcess)?)
    }
}

/// The helper entry point. It runs elevated, connects to the requester's pipe
/// and acts for the account that created the pipe.
pub async fn serve(cancel: &CancellationToken, name: &str) -> Result<()> {
    if !privileged() {
        bail!("the runner helper must be started through administrator authorization");
    }
    if !pipe_name(name) {
        bail!("invalid helper pipe name");
    }
    let program = executable()?;
    let pipe = ClientOptions::new().open(name)?;
    let mut server = 0;
    // SAFETY: the pipe is open, and server receives the answer.
    check(unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server) })?;
    let owner = requester(server, &program)?;
    trusted_executable(&program, &owner)?;
    let _ = HELPER_OWNER.set(owner);
    serve_connection(cancel, pipe, current_owner()).await
}

/// The account of the process that created the pipe, which must be this same
/// program.
fn requester(pid: u32, program: &str) -> Result<String> {
    let process = open_process(pid)?;
    if !resolve(&process_image(&process)?).is_ok_and(|image| same_path(&image, program)) {
        bail!("the request did not come from this application; nothing was changed");
    }
    Ok(process_user(&process)?)
}

/// Refuses administrator authorization for a program that an account other than
/// SYSTEM, Administrators, TrustedInstaller or the person asking could replace,
/// or whose folder it could plant a DLL in. As on macOS, code running as that
/// same person can still replace a copy they own (the default per-user
/// install); see the threat model.
fn trusted_executable(program: &str, user: &str) -> Result<()> {
    for (depth, path) in Path::new(program).ancestors().enumerate() {
        let path = path.to_str().context("this program's path is not valid text")?;
        let mask = [WRITE_FILE, WRITE_OWN_FOLDER].get(depth).copied().unwrap_or(WRITE_FOLDER_ABOVE);
        if let Some(who) = replaceable_by(path, mask, user)? {
            bail!(
                "refusing administrator authorization for {program}: {path} can be changed by another account ({who}). Install the app where only you and administrators can change it"
            );
        }
    }
    Ok(())
}
