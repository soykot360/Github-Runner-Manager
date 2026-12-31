//! Replaces the installed app with a verified package. Each system's part
//! receives only bytes that were checked against the signed manifest.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

pub use system::run_system_update;

use super::release::PACKAGE_LIMIT;
use super::settings::Store;
use super::{Update, compare, download};
use crate::platform::{hide_console, lock_file};
#[cfg(unix)]
use crate::runners::unattended;
use crate::task;
use anyhow::{Context, Result, anyhow, bail};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use tempfile::TempDir;
#[cfg(unix)]
use tempfile::TempPath;
use tokio_util::sync::CancellationToken;

const LIMIT: Duration = Duration::from_mins(15);

/// The product whose package owns this program's folder.
pub fn installed_product(product: &str) -> &str {
    #[cfg(windows)]
    return windows::installed_product(product);
    #[cfg(not(windows))]
    product
}

impl Update {
    /// Whether a fresh check found the very package reviewed before.
    pub fn matches_reviewed(&self, version: &str, source: &str, digest: &str) -> bool {
        self.status == "available"
            && self.artifact.as_ref().is_some_and(|a| !digest.is_empty() && a.sha256 == digest)
            && !version.is_empty()
            && version == self.version
            && !source.is_empty()
            && source == self.source
    }
}

/// Installs a checked release over the running one. Once the system's
/// installer has started, it finishes, so wait for the result after cancelling too.
pub async fn install(cancel: &CancellationToken, result: Update, product: &str) -> Result<Update> {
    if result.artifact.is_none() || result.status != "available" || compare(&format!("v{}", result.version), &format!("v{}", result.current)).is_le() {
        bail!("no newer verified update is available");
    }
    let product = product.to_owned();
    let runtime = tokio::runtime::Handle::current();
    let cancel = cancel.clone();
    task::blocking(move |token| {
        let token = token.child_token();
        let late = token.clone();
        let timer = runtime.spawn(async move {
            let _ = tokio::time::timeout(LIMIT, cancel.cancelled()).await;
            late.cancel();
        });
        let installed = system::install(&token, result, &product);
        timer.abort();
        installed
    })
    .await
}

/// The result of an installation; the downloaded package is gone by then.
fn installed(release: Update) -> Update {
    Update { status: "installed".into(), path: String::new(), ..release }
}

/// Downloads the package into a private folder that is removed when dropped.
fn install_download(token: &CancellationToken, result: Update) -> Result<(Update, TempDir)> {
    let folder = tempfile::Builder::new().prefix("install-").tempdir_in(Store::open()?.0)?;
    let release = task::wait(token, download(result, folder.path()))?;
    Ok((release, folder))
}

fn update_lock(token: &CancellationToken) -> Result<File> {
    let path = Store::open()?.0.join("install.lock");
    let lock = task::wait(token, async { Ok(lock_file(&path, LIMIT).await?) }).context("could not acquire the installation lock")?;
    lock.context("could not acquire the installation lock")
}

/// Runs a program that stops with the token, and returns what it printed.
fn output(token: &CancellationToken, mut command: Command) -> Result<String> {
    hide_console(&mut command);
    command.stdin(Stdio::null());
    let run = async { Ok(tokio::process::Command::from(command).kill_on_drop(true).output().await?) };
    let output = task::wait(token, run)?;
    if !output.status.success() {
        bail!("{}", output.status);
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn prints(token: &CancellationToken, program: &Path, argument: &str, version: &str) -> bool {
    let mut command = Command::new(program);
    command.arg(argument);
    output(token, command).is_ok_and(|printed| printed == version)
}

#[cfg(unix)]
fn extract_executable(archive: impl Read, name: &str, out: &mut File) -> Result<()> {
    let mut archive = tar::Archive::new(archive);
    for entry in archive.entries()? {
        let entry = entry?;
        let path = entry.path_bytes();
        if path.strip_prefix(b"./").unwrap_or(&path) != name.as_bytes() {
            continue;
        }
        let size = entry.size();
        if !entry.header().entry_type().is_file() || size == 0 || size > PACKAGE_LIMIT {
            bail!("the executable in the verified package is invalid");
        }
        if io::copy(&mut entry.take(size), out)? != size {
            bail!(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        return Ok(());
    }
    bail!("the verified package does not contain the expected executable")
}

/// Writes a new executable beside target; it is removed when dropped.
#[cfg(unix)]
fn stage_executable(target: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<TempPath> {
    use std::os::unix::fs::PermissionsExt;
    let folder = target.parent().context("the program has no folder")?;
    let mut file = tempfile::Builder::new().prefix(".ghrunner-executable-").tempfile_in(folder)?;
    write(file.as_file_mut())?;
    file.as_file().set_permissions(std::fs::Permissions::from_mode(0o755))?;
    Ok(file.into_temp_path()) // closed: a file open for writing cannot run
}

#[cfg(any(windows, test))]
const PREVIOUS: &str = ".ghrunner-previous";

/// Moves the named files aside before place writes new ones. Windows allows
/// renaming a loaded executable but not overwriting or deleting it, so the
/// previous files remain until the next update.
#[cfg(any(windows, test))]
fn replace_files(folder: &Path, names: &[String], place: impl FnOnce() -> Result<()>) -> Result<()> {
    use std::io::ErrorKind::NotFound;
    let previous = folder.join(PREVIOUS);
    match std::fs::remove_dir_all(&previous) {
        Err(e) if e.kind() != NotFound => {
            bail!("files from the previous update are still in use. Quit GitHub Runner Manager from its icon near the clock, close its other commands, then retry")
        }
        _ => fs_err::create_dir(&previous)?,
    }
    let mut attempted = Vec::new();
    let replace = || {
        for name in names {
            let moved = match move_aside(&folder.join(name), &previous.join(name)) {
                Ok(()) => true,
                Err(e) if e.kind() == NotFound => false,
                Err(e) => return Err(anyhow!(e).context(name.clone())),
            };
            attempted.push((name, moved));
        }
        place()
    };
    let Err(failure) = replace() else {
        return Ok(());
    };
    let restored = attempted.into_iter().map(|(name, moved)| {
        let restored = if moved { std::fs::rename(previous.join(name), folder.join(name)) } else { std::fs::remove_file(folder.join(name)) };
        match restored {
            Err(e) if moved || e.kind() != NotFound => Err(anyhow!(e).context(format!("restore the previous files from {}", previous.display()))),
            _ => Ok(()),
        }
    });
    crate::errors::join(std::iter::once(Err(failure)).chain(restored))
}

/// Renames, waiting up to two seconds while another process (on Windows
/// typically an antivirus scan) holds the file open without sharing.
#[cfg(any(windows, test))]
fn move_aside(from: &Path, to: &Path) -> io::Result<()> {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION
    let held_open = |e: &io::Error| cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33));
    for _ in 0..20 {
        match std::fs::rename(from, to) {
            Err(e) if held_open(&e) => std::thread::sleep(Duration::from_millis(100)),
            result => return result,
        }
    }
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appupdate::Artifact;
    use std::fs;

    #[test]
    fn a_failed_replacement_brings_the_old_files_back() {
        for fail in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let file = |name: &str| folder.path().join(name);
            let read = |name: &str| fs::read_to_string(file(name)).ok();
            fs::write(file("app.exe"), "old").unwrap();
            fs::write(file("user.txt"), "keep").unwrap();
            fs::create_dir(file(PREVIOUS)).unwrap();
            fs::write(file(PREVIOUS).join("stale.dll"), "stale").unwrap();
            let result = replace_files(folder.path(), &["app.exe".into(), "new.dll".into()], || {
                assert!(!file("app.exe").exists(), "the running file was not moved aside");
                fs::write(file("app.exe"), "new")?;
                fs::write(file("new.dll"), "new")?;
                if fail { Err(anyhow!("installer failed")) } else { Ok(()) }
            });
            assert_eq!(result.map_err(|e| e.to_string()), if fail { Err("installer failed".into()) } else { Ok(()) });
            let (app, library) = if fail { ("old", None) } else { ("new", Some("new".to_owned())) };
            assert_eq!((read("app.exe").as_deref(), read("new.dll"), read("user.txt").as_deref()), (Some(app), library, Some("keep")));
            assert!(!file(PREVIOUS).join("stale.dll").exists(), "a stale file was kept");
        }
    }

    #[test]
    fn only_the_reviewed_package_matches() {
        let artifact = Some(Artifact { sha256: "digest".into(), ..Artifact::default() });
        let found = Update { status: "available".into(), version: "1.2.3".into(), source: "commit".into(), artifact, ..Update::default() };
        for (version, source, digest, want) in [
            ("1.2.3", "commit", "digest", true),
            ("1.2.4", "commit", "digest", false),
            ("1.2.3", "other", "digest", false),
            ("1.2.3", "commit", "other", false),
            ("", "", "", false),
        ] {
            assert_eq!(found.matches_reviewed(version, source, digest), want, "{version} {source} {digest}");
        }
        assert!(!Update { status: "verified".into(), ..found }.matches_reviewed("1.2.3", "commit", "digest"));
        assert!(!Update { status: "available".into(), artifact: Some(Artifact::default()), ..Update::default() }.matches_reviewed("", "", ""));
    }

    #[cfg(unix)]
    #[test]
    fn only_the_named_executable_is_extracted() {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, data) in [("./usr/bin/other", "other"), ("./usr/bin/ghrunner", "program"), ("./usr/bin/empty", "")] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            archive.append_data(&mut header, name, data.as_bytes()).unwrap();
        }
        let archive = archive.into_inner().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let extract = |name: &str| stage_executable(&folder.path().join("ghrunner"), |out| extract_executable(archive.as_slice(), name, out));
        assert_eq!(fs::read_to_string(extract("usr/bin/ghrunner").unwrap()).unwrap(), "program");
        assert!(extract("usr/bin/empty").is_err());
        assert!(extract("usr/bin/missing").is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0, "a staged file was left behind");
    }
}
