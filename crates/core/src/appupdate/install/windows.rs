use super::*;
use crate::appupdate::{executable, relaunch};
use crate::runners::known_folder;
use regex::Regex;
use std::path::PathBuf;
use std::sync::LazyLock;
use windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData;

pub async fn run_system_update(_: &CancellationToken, _: &str, _: &str, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
    bail!("system package updates are only available on supported Ubuntu installations")
}

/// Whether folder is the one the installer uses.
fn is_installer_folder(folder: &Path) -> bool {
    known_folder(&FOLDERID_LocalAppData).is_some_and(|local| {
        let expected = PathBuf::from(local).join("Programs").join("GitHub Runner Manager");
        folder.as_os_str().eq_ignore_ascii_case(expected.as_os_str())
    })
}

/// The package that owns every program in this folder, so the CLI never
/// replaces libraries under a Desktop from another release.
pub fn installed_product(product: &str) -> &str {
    match executable().ok().as_deref().and_then(Path::parent) {
        Some(folder) if folder.join("ghrunner-desktop.exe").exists() => {
            if is_installer_folder(folder) {
                "desktop"
            } else {
                "portable"
            }
        }
        _ => product,
    }
}

pub fn install(token: &CancellationToken, result: Update, product: &str) -> Result<Update> {
    let program = executable()?;
    let folder = program.parent().context("the program has no folder")?;
    let native = result.artifact.as_ref().is_some_and(|a| a.name.ends_with(".exe"));
    if native && !is_installer_folder(folder) {
        bail!("this copy was not installed by the Windows installer. Install the verified package again");
    }
    let (release, _download) = install_download(token, result)?;
    let _lock = update_lock(token)?;

    let mut stage = None;
    let names = if native {
        let mut names: Vec<String> = ["ghrunner.exe", "ghrunner-desktop.exe", "uninstall.exe"].map(Into::into).into();
        for entry in fs_err::read_dir(folder)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("lib") && lower.ends_with(".dll") {
                names.push(name);
            }
        }
        names
    } else {
        let staging = tempfile::Builder::new().prefix(".ghrunner-stage-").tempdir_in(folder);
        let staging = staging.map_err(|_| anyhow!("could not stage the update beside the application. Check permission to write to its folder"))?;
        let names = extract_programs(release.path.as_ref(), staging.path())?;
        verify_programs(token, staging.path(), &names, &release.version)?;
        stage = Some(staging);
        names
    };
    let running = program.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if !names.contains(&running) {
        bail!("the verified package does not contain {running}");
    }
    task::check(token)?;
    replace_files(folder, &names, || {
        if let Some(stage) = &stage {
            for name in &names {
                fs_err::rename(stage.path().join(name), folder.join(name))?;
            }
        } else {
            // Not tied to the token: a stopped installer would leave a partial app.
            let status = Command::new(&release.path).arg("/S").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            let status = status.context("the verified installer did not complete")?;
            if !status.success() {
                bail!("the verified installer did not complete: {status}");
            }
            verify_programs(token, folder, &names, &release.version)?;
        }
        if product == "desktop" {
            relaunch(&program)?;
        }
        Ok(())
    })?;
    Ok(installed(release))
}

fn extract_programs(archive: &Path, stage: &Path) -> Result<Vec<String>> {
    static PROGRAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-][A-Za-z0-9._-]*\.(?:exe|dll)$").unwrap());
    let mut archive = zip::ZipArchive::new(io::BufReader::new(File::open(archive)?))?;
    let (mut names, mut total) = (Vec::new(), 0u64);
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at)?;
        let name = entry.name()?.replace('\\', "/");
        let name = name.strip_prefix("GitHub Runner Manager/").unwrap_or(&name).to_owned();
        if !PROGRAM.is_match(&name) {
            continue;
        }
        let size = entry.size();
        total = total.saturating_add(size);
        if !entry.is_file() || total > PACKAGE_LIMIT || names.contains(&name) {
            bail!("the verified package contains an invalid executable");
        }
        // The reader fails unless the entry has its declared checksum.
        let mut out = File::create_new(stage.join(&name))?;
        if io::copy(&mut entry.by_ref().take(size + 1), &mut out)? != size {
            bail!("the verified package contains an invalid executable");
        }
        names.push(name);
    }
    Ok(names)
}

fn verify_programs(token: &CancellationToken, folder: &Path, names: &[String], version: &str) -> Result<()> {
    for (name, argument) in [("ghrunner.exe", "version"), ("ghrunner-desktop.exe", "--version")] {
        if names.iter().any(|n| n == name) && !prints(token, &folder.join(name), argument, version) {
            bail!("the updated {name} does not match the verified release");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn only_programs_at_the_top_are_extracted() {
        let folder = tempfile::tempdir().unwrap();
        let archive = folder.path().join("update.zip");
        let mut out = zip::ZipWriter::new(File::create(&archive).unwrap());
        for name in ["GitHub Runner Manager/ghrunner.exe", "libcrypto-3-x64.dll", "../evil.exe", r"..\evil.dll", "licenses/x.exe", "C:evil.exe", "LICENSE"] {
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(b"x").unwrap();
        }
        out.finish().unwrap();
        let stage = folder.path().join("stage");
        fs::create_dir(&stage).unwrap();
        assert_eq!(extract_programs(&archive, &stage).unwrap(), ["ghrunner.exe", "libcrypto-3-x64.dll"]);
    }

    #[test]
    fn a_running_program_can_be_moved_aside() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("app.exe");
        fs::copy(r"C:\Windows\System32\ping.exe", &program).unwrap();
        let mut running = Command::new(&program).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let mut moved = false;
        let result = replace_files(folder.path(), &["app.exe".into()], || {
            moved = !program.exists();
            bail!("stop here")
        });
        let restored = program.exists();
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(moved && restored && result.is_err(), "{result:?}");
    }

    #[test]
    fn a_file_held_open_is_waited_for() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("app.exe"), folder.path().join("old.exe"));
        fs::write(&from, "x").unwrap();
        // Shared for reading only, as a scanner opens it: a rename fails until it is closed.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(&from).unwrap();
        assert!(fs::rename(&from, &to).is_err());
        let scanner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        move_aside(&from, &to).unwrap();
        scanner.join().unwrap();
    }
}
