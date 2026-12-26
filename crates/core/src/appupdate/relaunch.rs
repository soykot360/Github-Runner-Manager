//! Starting the updated Desktop in place of the running one.
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Followed by a process ID, starts Desktop once that process has ended. Only
/// one Desktop runs at a time: a copy started earlier would hand over to the
/// one it replaces and exit.
const AFTER: &str = "--after";

/// Starts Desktop from program; it opens once this process has ended.
pub fn relaunch(program: &Path) -> io::Result<()> {
    let mut command = Command::new(program);
    command.args([AFTER, &std::process::id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // A new session, so Desktop outlives the process it replaces.
    #[cfg(target_os = "linux")]
    // SAFETY: setsid is safe between fork and exec.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut command, || rustix::process::setsid().map(drop).map_err(Into::into));
    }
    command.spawn().map(drop)
}

/// Waits for the process named by the arguments of a relaunch.
pub fn wait_for_replaced(args: &[OsString]) {
    if let [after, pid] = args
        && after == AFTER
        && let Some(pid) = pid.to_str().and_then(|p| p.parse().ok()).filter(|p| *p > 0)
    {
        wait_for_exit(pid, Duration::from_secs(15));
    }
}

#[cfg(unix)]
fn wait_for_exit(pid: i32, limit: Duration) {
    let Some(process) = rustix::process::Pid::from_raw(pid) else {
        return;
    };
    let deadline = std::time::Instant::now() + limit;
    while std::time::Instant::now() < deadline && rustix::process::test_kill_process(process).is_ok() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(windows)]
fn wait_for_exit(pid: i32, limit: Duration) {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: the handle is checked, and closed when it is dropped.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid as u32);
        if !process.is_null() {
            let process = OwnedHandle::from_raw_handle(process);
            WaitForSingleObject(process.as_raw_handle(), limit.as_millis() as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_relaunch_waits_for_the_replaced_process() {
        let mut child = Command::new(std::env::current_exe().unwrap()).args(["--list", "no-such-test"]).stdout(Stdio::null()).spawn().unwrap();
        let pid = child.id() as i32;
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        let start = Instant::now();
        wait_for_exit(pid, Duration::from_secs(20));
        assert!(start.elapsed() < Duration::from_secs(15), "did not notice that the process ended");
        reaper.join().unwrap();

        let start = Instant::now();
        wait_for_exit(std::process::id() as i32, Duration::from_millis(200));
        assert!(start.elapsed() >= Duration::from_millis(190), "did not wait for a running process");
        let start = Instant::now();
        for args in [&[][..], &["--after"], &["--after", "x"], &["--after", "-1"], &["other", "1"]] {
            wait_for_replaced(&args.iter().map(OsString::from).collect::<Vec<_>>());
        }
        assert!(start.elapsed() < Duration::from_secs(1), "waited without a process to wait for");
    }
}
