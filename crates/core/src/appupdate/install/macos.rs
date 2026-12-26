use super::*;
use crate::appupdate::executable;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::path::PathBuf;

const BUNDLE: &str = "GitHub Runner Manager.app";
const BUNDLE_ID: &str = "io.github.soykot360.GitHubRunnerManager";
const PROGRAM: &str = "Contents/MacOS/ghrunner-desktop";

pub async fn run_system_update(_: &CancellationToken, _: &str, _: &str, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
    bail!("system package updates are only available on supported Ubuntu installations")
}

/// The app this program runs from, if it is in an Applications folder.
fn installed_bundle() -> Option<PathBuf> {
    let program = executable().ok()?;
    let bundle = program.ancestors().nth(3)?;
    let folder = bundle.parent()?;
    let personal = std::env::home_dir().is_some_and(|home| folder == home.join("Applications"));
    let known = program == bundle.join(PROGRAM) && bundle.file_name() == Some(BUNDLE.as_ref()) && (folder == Path::new("/Applications") || personal);
    known.then(|| bundle.into())
}

pub fn install(token: &CancellationToken, result: Update, product: &str) -> Result<Update> {
    let bundle = installed_bundle();
    if product == "desktop" && bundle.is_none() {
        bail!("run GitHub Runner Manager from Applications or your personal Applications folder");
    }
    let (release, _folder) = install_download(token, result)?;
    let _lock = update_lock(token)?;
    match bundle.filter(|_| product == "desktop") {
        Some(bundle) => install_bundle(token, &bundle, &release)?,
        None => install_cli(token, &release)?,
    }
    Ok(installed(release))
}

fn run(token: &CancellationToken, program: &str, arguments: &[&str], paths: &[&Path]) -> Result<String> {
    let mut command = Command::new(program);
    command.args(arguments).args(paths);
    output(token, command)
}

fn install_bundle(token: &CancellationToken, bundle: &Path, release: &Update) -> Result<()> {
    let folder = bundle.parent().context("the app has no folder")?;
    let work = tempfile::Builder::new().prefix(".ghrunner-update-").tempdir_in(folder);
    let work = work.map_err(|_| anyhow!("could not stage the update beside the installed app. Check permission to write to Applications"))?;
    let mount = work.path().join("image");
    fs_err::create_dir(&mount)?;
    run(token, "/usr/bin/hdiutil", &["attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint"], &[&mount, release.path.as_ref()])
        .map_err(|_| anyhow!("macOS could not mount the verified update image"))?;
    let stage = work.path().join(BUNDLE);
    let copied = run(token, "/usr/bin/ditto", &[], &[&mount.join(BUNDLE), &stage]);
    // Also after the update was stopped: the image must not stay mounted.
    let mut detach = tokio::process::Command::new("/usr/bin/hdiutil");
    detach.arg("detach").arg(&mount).stdin(Stdio::null()).kill_on_drop(true);
    let detached = task::wait(&CancellationToken::new(), async { Ok(tokio::time::timeout(Duration::from_secs(20), detach.output()).await??) });
    if !detached.is_ok_and(|o| o.status.success()) {
        let _ = work.keep();
        bail!("macOS could not eject the update image. The installed app was left in place");
    }
    copied.map_err(|_| anyhow!("macOS could not stage the application bundle"))?;
    validate_bundle(token, &stage, &release.version)?;
    validate_bundle(token, bundle, &release.current).context("the installed app changed before replacement")?;
    let relaunch = || if unattended() { Ok(()) } else { run(token, "/usr/bin/open", &["-n"], &[bundle]).map(drop) };
    let activated = activate_bundle(&stage, bundle, relaunch);
    if activated.as_ref().is_err_and(|e| e.is::<RollbackFailed>()) {
        let _ = work.keep();
    }
    activated
}

/// The previous app is still in the staging folder, which must stay.
#[derive(Debug)]
struct RollbackFailed(PathBuf);

impl std::fmt::Display for RollbackFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "automatic rollback failed; the previous app is available at {}", self.0.display())
    }
}

impl std::error::Error for RollbackFailed {}

fn activate_bundle(stage: &Path, installed: &Path, relaunch: impl FnOnce() -> Result<()>) -> Result<()> {
    let swap = || renameat_with(CWD, stage, CWD, installed, RenameFlags::EXCHANGE);
    swap().context("could not replace the app atomically")?;
    if relaunch().is_err() {
        swap().map_err(|_| RollbackFailed(stage.into()))?;
        bail!("macOS could not relaunch the update. The previous app was restored");
    }
    Ok(())
}

fn validate_bundle(token: &CancellationToken, bundle: &Path, version: &str) -> Result<()> {
    if !bundle.symlink_metadata().is_ok_and(|info| info.is_dir()) {
        bail!("expected a regular macOS app bundle");
    }
    for (field, expected) in [("CFBundleIdentifier", BUNDLE_ID), ("CFBundleExecutable", "ghrunner-desktop"), ("RunnerManagerVersion", version)] {
        let found = run(token, "/usr/libexec/PlistBuddy", &["-c", &format!("Print :{field}")], &[&bundle.join("Contents/Info.plist")]);
        if !found.is_ok_and(|f| f == expected) {
            bail!("macOS bundle metadata does not match {field}");
        }
    }
    run(token, "/usr/bin/codesign", &["--verify", "--deep", "--strict"], &[bundle]).map_err(|_| anyhow!("macOS rejected the application bundle signature"))?;
    verify_executable(&bundle.join(PROGRAM))
}

/// The program must be a 64-bit Mach-O file for this processor.
fn verify_executable(path: &Path) -> Result<()> {
    let mut header = [0; 8];
    File::open(path).and_then(|mut f| f.read_exact(&mut header)).map_err(|_| anyhow!("macOS update contains an unreadable executable"))?;
    let word = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    if word(0) != 0xfeed_facf {
        bail!("macOS update contains an unreadable executable");
    }
    if word(4) != if cfg!(target_arch = "aarch64") { 0x0100_000c } else { 0x0100_0007 } {
        bail!("the macOS update executable uses a different architecture");
    }
    Ok(())
}

fn install_cli(token: &CancellationToken, release: &Update) -> Result<()> {
    let target = executable()?;
    let stage = stage_executable(&target, |out| {
        let package = flate2::read::GzDecoder::new(fs_err::File::open(&release.path)?);
        extract_executable(package, "ghrunner-cli/ghrunner", out)
    })?;
    verify_executable(&stage)?;
    run(token, "/usr/bin/codesign", &["--verify", "--strict"], &[&stage]).map_err(|_| anyhow!("macOS rejected the updated CLI signature"))?;
    if !prints(token, &stage, "version", &release.version) {
        bail!("the staged CLI version does not match the verified release");
    }
    Ok(fs_err::rename(&stage, &target)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_failed_relaunch_restores_the_installed_app() {
        let root = tempfile::tempdir().unwrap();
        let (target, stage) = (root.path().join("installed.app"), root.path().join("staged.app"));
        for (path, marker) in [(&target, "original"), (&stage, "replacement")] {
            fs::create_dir(path).unwrap();
            fs::write(path.join("marker"), marker).unwrap();
        }
        let marker = || fs::read_to_string(target.join("marker")).unwrap();
        assert!(activate_bundle(&stage, &target, || Err(anyhow!("launch failed"))).is_err());
        assert_eq!(marker(), "original");
        activate_bundle(&stage, &target, || Ok(())).unwrap();
        assert_eq!(marker(), "replacement");
    }

    #[test]
    fn only_programs_for_this_processor_are_accepted() {
        verify_executable(&std::env::current_exe().unwrap()).unwrap();
        assert!(verify_executable(Path::new("/etc/hosts")).is_err());
    }
}
