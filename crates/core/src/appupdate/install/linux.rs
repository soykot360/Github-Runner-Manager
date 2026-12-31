use super::*;
use crate::appupdate::{check, executable, parse, relaunch};
use crate::errors::join;
use std::fs;
use std::path::PathBuf;
use std::process::ExitStatus;

fn program(product: &str) -> &'static str {
    if product == "desktop" { "ghrunner-desktop" } else { "ghrunner" }
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

/// Passes a child's output to standard error. Behind SSH that pipe breaks with
/// the connection, and APT must still finish what it started.
fn run_quietly(mut command: Command) -> io::Result<ExitStatus> {
    let (mut from, to) = io::pipe()?;
    command.stdin(Stdio::null()).stdout(to.try_clone()?).stderr(to);
    let mut child = command.spawn()?;
    drop(command); // which holds the pipe open too
    let mut buffer = [0; 8192];
    while let Ok(n @ 1..) = from.read(&mut buffer) {
        let _ = io::Write::write_all(&mut io::stderr(), &buffer[..n]);
    }
    child.wait()
}

fn done(status: io::Result<ExitStatus>) -> Result<()> {
    match status? {
        status if status.success() => Ok(()),
        status => bail!("{status}"),
    }
}

/// Asks the system to run target, an installed package's program, as root to
/// install the reviewed release over itself (`run_system_update`).
fn system_update(target: &Path, product: &str, result: &Update) -> Result<()> {
    let digest = result.artifact.as_ref().map_or("", |a| &a.sha256);
    let mut command = match (unattended(), product) {
        (true, _) => {
            let mut sudo = Command::new("/usr/bin/sudo");
            sudo.args(["-n", "--"]);
            sudo
        }
        (false, "cli") => Command::new("/usr/bin/sudo"),
        _ => Command::new("/usr/bin/pkexec"),
    };
    command.arg(target).args(["--system-update", &result.channel, &result.version, &result.source, digest]);
    if unattended() {
        return done(run_quietly(command)).context("the update did not complete; it needs root or sudo without a password on that computer");
    }
    // Standard output carries the CLI's JSON result.
    done(command.stdout(io::stderr()).status()).context("the authorized package update did not complete")
}

/// Finds the same release of the other installed package, Desktop or CLI, so
/// that one APT transaction keeps both on one version.
fn companion(token: &CancellationToken, release: &Update, product: &str) -> Result<Option<Update>> {
    let (other, name) = if product == "cli" { ("desktop", "ghrunner-desktop") } else { ("cli", "ghrunner-cli") };
    // dpkg-query fails for a package it has never seen
    let status = Command::new("/usr/bin/dpkg-query").args(["-W", "-f", "${db:Status-Status} ${Version}", name]).stdin(Stdio::null()).output()?;
    let Some(current) = companion_version(&String::from_utf8_lossy(&status.stdout), &release.version) else {
        return Ok(None);
    };
    let found = task::wait(token, check(&current, &release.channel, other)).and_then(|found| {
        if found.artifact.is_none() || found.version != release.version || found.source != release.source {
            bail!("the release has no matching package");
        }
        Ok(found)
    });
    found.map(Some).with_context(|| format!("{name} is installed too and could not be updated with it; nothing was changed"))
}

/// The version in dpkg-query's "STATUS VERSION" if that package is installed
/// and older than release.
fn companion_version(status: &str, release: &str) -> Option<String> {
    let version = status.strip_prefix("installed ")?.trim().replacen('~', "-", 1);
    let tag = format!("v{version}");
    (parse(&tag).is_some() && compare(&tag, &format!("v{release}")).is_lt()).then_some(version)
}

/// What the system's authorization tools run as root, from the root-owned
/// installed program. It finds and verifies the release again.
pub async fn run_system_update(cancel: &CancellationToken, current: &str, channel: &str, product: &str, version: &str, source: &str, digest: &str) -> Result<()> {
    if !is_root() || !executable().is_ok_and(|e| e == Path::new("/usr/bin").join(program(product))) {
        bail!("system updates require the installed package and OS authorization");
    }
    let found = task::until(cancel, check(current, channel, product)).await?;
    if !found.matches_reviewed(version, source, digest) {
        bail!("the authorized update changed. Check the current release before retrying");
    }
    super::install(cancel, found, product).await.map(drop)
}

pub fn install(token: &CancellationToken, result: Update, product: &str) -> Result<Update> {
    let target = executable()?;
    let system = target == Path::new("/usr/bin").join(program(product));
    if system && !is_root() {
        system_update(&target, product, &result)?;
        if product == "desktop" && !unattended() {
            relaunch(&target).map_err(|_| anyhow!("the package was updated but Desktop could not relaunch"))?;
        }
        return Ok(Update { status: "installed".into(), ..result });
    }
    let _lock = update_lock(token)?;
    let (release, _folder) = install_download(token, result)?;
    if !system {
        install_portable(token, &target, product, &release)?;
        return Ok(installed(release));
    }
    let mut packages = vec![release.path.clone()];
    let mut _other_folder = None;
    if let Some(other) = companion(token, &release, product)? {
        let (other, folder) = install_download(token, other)?;
        packages.push(other.path);
        _other_folder = Some(folder);
    }
    task::check(token)?;
    // Not tied to the token: APT completes its transaction even if the window is closed.
    let mut apt = Command::new("/usr/bin/apt-get");
    apt.args(["-o", "DPkg::Lock::Timeout=60", "--no-remove", "-y", "install"]).args(packages).env("DEBIAN_FRONTEND", "noninteractive");
    done(run_quietly(apt)).context("APT could not complete the verified update")?;
    Ok(installed(release))
}

fn install_portable(token: &CancellationToken, target: &Path, product: &str, release: &Update) -> Result<()> {
    let stage = stage_executable(target, |out| {
        let mut unpack = Command::new("/usr/bin/dpkg-deb").arg("--fsys-tarfile").arg(&release.path).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
        let mut archive = unpack.stdout.take().context("dpkg-deb has no output")?;
        let extracted = extract_executable(&mut archive, &format!("usr/bin/{}", program(product)), out);
        let drained = io::copy(&mut archive, &mut io::sink()).map(drop).map_err(Into::into);
        join([extracted, drained, done(unpack.wait())])
    })?;
    if !prints(token, &stage, if product == "desktop" { "--version" } else { "version" }, &release.version) {
        bail!("the staged Linux executable does not match the verified release");
    }
    if product == "cli" {
        return Ok(fs_err::rename(&stage, target)?);
    }
    activate_desktop(&stage, target, || if unattended() { Ok(()) } else { relaunch(target) })
}

fn activate_desktop(stage: &Path, target: &Path, relaunch: impl FnOnce() -> io::Result<()>) -> Result<()> {
    let folder = target.parent().context("the program has no folder")?;
    let previous = tempfile::Builder::new().prefix(".ghrunner-previous-").tempfile_in(folder)?.into_temp_path();
    fs::remove_file(&previous)?;
    fs_err::hard_link(target, &previous)?;
    fs_err::rename(stage, target)?;
    let Err(failure) = relaunch() else {
        return Ok(());
    };
    if let Err(e) = fs::rename(&previous, target) {
        let kept: PathBuf = previous.keep()?;
        return join([
            Err(anyhow!(failure).context("updated Desktop could not relaunch")),
            Err(anyhow!(e).context(format!("restore the previous executable from {}", kept.display()))),
        ]);
    }
    Err(anyhow!(failure).context("updated Desktop could not relaunch; the previous executable was restored"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_relaunch_keeps_the_previous_desktop() {
        for blocked in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let (target, stage) = (folder.path().join("ghrunner-desktop"), folder.path().join("staged"));
            fs::write(&target, "previous").unwrap();
            fs::write(&stage, "updated").unwrap();
            let result = activate_desktop(&stage, &target, || {
                assert_eq!(fs::read_to_string(&target)?, "updated");
                if blocked {
                    // A folder in its place prevents restoring the file.
                    fs::remove_file(&target)?;
                    fs::create_dir(&target)?;
                }
                Err(io::Error::other("launch failed"))
            });
            let message = format!("{:#}", result.unwrap_err());
            assert!(message.contains("launch failed"), "{message}");
            let mut kept: Vec<_> = fs::read_dir(folder.path()).unwrap().map(|e| e.unwrap().path()).filter(|p| *p != target).collect();
            let previous = if blocked { kept.remove(0) } else { target };
            assert_eq!(fs::read_to_string(previous).unwrap(), "previous");
            assert!(kept.is_empty() && message.contains(if blocked { "restore the previous executable from" } else { "was restored" }), "{message}");
        }
    }

    #[test]
    fn the_other_package_is_updated_only_when_older() {
        for (status, want) in [
            ("installed 0.1.1~beta.5", Some("0.1.1-beta.5")),
            ("installed 0.1.1~beta.9", Some("0.1.1-beta.9")),
            ("installed 1.0.0", None),
            ("installed 1.0.1", None),
            ("config-files 0.1.1~beta.5", None),
            ("", None),
        ] {
            assert_eq!(companion_version(status, "1.0.0").as_deref(), want, "{status}");
        }
    }

    #[test]
    fn a_quiet_command_reports_its_exit() {
        let shell = |script: &str| {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script]);
            done(run_quietly(command))
        };
        assert!(shell("echo out; echo err >&2").is_ok());
        assert!(shell("exit 3").is_err());
    }
}
