//! What differs between operating systems for the whole program.
use anyhow::{Context, Result, bail};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The release this program was built as.
pub const VERSION: &str = match option_env!("GHRUNNER_VERSION") {
    Some(version) => version,
    None => "development",
};

/// The system's name as releases, records and JSON output spell it.
pub fn os() -> &'static str {
    match env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

pub fn arch() -> &'static str {
    match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn set(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|v| !v.is_empty())
}

/// This program's file. After an upgrade Linux still names the replaced one,
/// with a note behind it; the new one has its place.
pub fn program() -> io::Result<PathBuf> {
    env::current_exe().map(in_place)
}

fn in_place(program: PathBuf) -> PathBuf {
    match program.to_str().and_then(|path| path.strip_suffix(" (deleted)")) {
        Some(path) if cfg!(target_os = "linux") => path.into(),
        _ => program,
    }
}

/// The folder for this person's settings.
pub fn config_dir() -> Result<PathBuf> {
    if cfg!(windows) {
        return set("AppData").map(PathBuf::from).context("%AppData% is not defined");
    }
    if !cfg!(target_os = "macos")
        && let Some(dir) = set("XDG_CONFIG_HOME")
    {
        if !Path::new(&dir).is_absolute() {
            bail!("path in $XDG_CONFIG_HOME is relative");
        }
        return Ok(dir.into());
    }
    let home = PathBuf::from(set("HOME").context("neither $XDG_CONFIG_HOME nor $HOME are defined")?);
    Ok(home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }))
}

/// The folder for everything this app keeps for the person.
pub fn app_dir() -> Result<PathBuf> {
    let local = set("LOCALAPPDATA").map(PathBuf::from).filter(|p| cfg!(windows) && p.is_absolute());
    Ok(local.map_or_else(config_dir, Ok)?.join("GitHubRunnerManager"))
}

/// Creates folder if it is missing, and refuses one that others can open.
pub fn private_folder(folder: &Path, refusal: &'static str) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    let info = fs_err::symlink_metadata(folder)?;
    #[cfg(unix)]
    let private = std::os::unix::fs::PermissionsExt::mode(&info.permissions()) & 0o077 == 0;
    #[cfg(not(unix))]
    let private = true;
    if !info.is_dir() || !private {
        bail!(refusal);
    }
    Ok(())
}

/// Locks the file at path until the result is dropped; None after limit.
pub async fn lock_file(path: &Path, limit: Duration) -> io::Result<Option<File>> {
    let mut options = File::options();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    let deadline = Instant::now() + limit;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => return Ok(None),
            Err(TryLockError::WouldBlock) => tokio::time::sleep(Duration::from_millis(25)).await,
        }
    }
}

/// A program was found only through a relative entry in PATH, so whoever
/// controls the working folder would choose what runs.
#[derive(Debug)]
pub struct InWorkingDirectory;

impl std::fmt::Display for InWorkingDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cannot run executable found relative to current directory")
    }
}

impl std::error::Error for InWorkingDirectory {}

/// Finds a program the way a shell would.
pub fn look_path(name: impl AsRef<OsStr>) -> Result<PathBuf> {
    let name = Path::new(name.as_ref());
    if name.components().count() > 1 {
        return executable(name).with_context(|| format!("{} is not an executable file", name.display()));
    }
    let folders = env::var_os("PATH").unwrap_or_default();
    for folder in env::split_paths(&folders) {
        let folder = if folder.as_os_str().is_empty() { PathBuf::from(".") } else { folder };
        if let Some(found) = executable(&folder.join(name)) {
            if !found.is_absolute() {
                bail!(InWorkingDirectory);
            }
            return Ok(found);
        }
    }
    bail!("{}: executable file not found in $PATH", name.display())
}

#[cfg(unix)]
fn executable(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let info = path.metadata().ok()?;
    (info.is_file() && info.permissions().mode() & 0o111 != 0).then(|| path.into())
}

#[cfg(windows)]
fn executable(path: &Path) -> Option<PathBuf> {
    let extensions = env::var("PATHEXT").unwrap_or_else(|_| ".com;.exe;.bat;.cmd".into()).to_lowercase();
    let mut extensions = extensions.split(';').filter(|e| !e.is_empty());
    let has_extension = path.extension().is_some_and(|e| extensions.clone().any(|x| x[1..].eq_ignore_ascii_case(&e.to_string_lossy())));
    if has_extension && path.is_file() {
        return Some(path.into());
    }
    extensions.find_map(|extension| {
        let mut full = path.as_os_str().to_owned();
        full.push(extension);
        Some(PathBuf::from(full)).filter(|p| p.is_file())
    })
}

/// Keeps a command the Desktop starts from flashing a console window: only
/// Windows opens one, and the Desktop has none to share.
pub fn hide_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_replaced_program_is_found_where_it_was() {
        let path = |text: &str| super::in_place(text.into()).into_os_string().into_string().unwrap();
        assert_eq!(path("/usr/bin/ghrunner"), "/usr/bin/ghrunner");
        let after = if cfg!(target_os = "linux") { "/usr/bin/ghrunner" } else { "/usr/bin/ghrunner (deleted)" };
        assert_eq!(path("/usr/bin/ghrunner (deleted)"), after);
    }
}
