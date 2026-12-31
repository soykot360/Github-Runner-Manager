//! Puts this version of the app on a computer with Ubuntu or Windows over SSH.
use crate::Backend;
use crate::computers::{BAD_ADDRESS, beginning, connection_error, powershell, start, valid};
use anyhow::{Result, anyhow, bail};
use ghrunner_core::appupdate::{download_for_ubuntu, download_for_windows};
use ghrunner_core::platform::VERSION;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

// Each answer starts with a marker, to tell it from a greeting of the other shell.
const MARKER: &str = "ghrunner-setup:";

pub const PROBE: &str =
    r#"sh -c 'if [ -r /etc/os-release ]; then . /etc/os-release; fi; echo "ghrunner-setup:$(uname -s) $(uname -m) ${ID:-unknown} ${VERSION_ID:-unknown}"'"#;

/// Names the app's installed packages. The command-line tool is last: it is the
/// one that answers, so an update that stops halfway is offered again.
const INSTALLED: &str = r#"sh -c 'p=; for n in desktop cli; do [ "$(dpkg-query -W -f "\${db:Status-Status}" "ghrunner-$n" 2>/dev/null)" = installed ] && p="$p $n"; done; echo "ghrunner-setup:$p"'"#;

/// Reads the package from standard input, checks that all of it arrived and
/// installs it. APT writes to a file, so it finishes what it started even if
/// the connection drops. DIGEST is replaced by the verified checksum.
const INSTALL: &str = concat!(
    r#"sh -c 's=; if [ "$(id -u)" != 0 ]; then s="sudo -n"; $s true 2>/dev/null || { echo "ghrunner-setup:sudo"; exit 1; }; fi; "#,
    r#"d=$(mktemp -d) || exit 1; trap "rm -rf \"$d\"" EXIT; trap "exit 1" HUP PIPE TERM; cat > "$d/ghrunner.deb"; "#,
    r#"echo "DIGEST  $d/ghrunner.deb" | sha256sum -c >/dev/null 2>&1 || { echo "ghrunner-setup:transfer"; exit 1; }; "#,
    r#"apt() { $s env DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 "$@" >"$d/log" 2>&1 </dev/null; }; "#,
    r#"add() { apt --no-remove -y install "$d/ghrunner.deb"; }; "#,
    r#"add || { apt update; add; } || { echo "ghrunner-setup:apt $(tail -n 4 "$d/log" | tr "\n" " ")"; exit 1; }; echo "ghrunner-setup:done"'"#
);

pub const WINDOWS_PROBE: &str = r#""ghrunner-setup:windows $([Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE', 'Machine'))""#;

/// Does on Windows what INSTALL does. The installer works for the person who signs in, without administrator rights.
const WINDOWS_INSTALL: &str = r#"$ErrorActionPreference = 'Stop'
$f = Join-Path ([IO.Path]::GetTempPath()) "ghrunner-$([guid]::NewGuid()).exe"
$answer = 'transfer'
try {
  $o = [IO.File]::Create($f)
  try { [Console]::OpenStandardInput().CopyTo($o) } finally { $o.Dispose() }
  if ((Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash -eq 'DIGEST') {
    $code = (Start-Process -FilePath $f -ArgumentList '/S' -Wait -PassThru).ExitCode
    $answer = if ($code) { "installer $code" } else { 'done' }
  }
} finally { Remove-Item -LiteralPath $f -Force -ErrorAction SilentlyContinue }
"ghrunner-setup:$answer""#;

/// The architecture in the answer of WINDOWS_PROBE.
fn windows_arch(answer: &str) -> Option<&'static str> {
    match answer.strip_prefix("windows ")? {
        "AMD64" => Some("amd64"),
        "ARM64" => Some("arm64"),
        _ => None,
    }
}

/// The Ubuntu release and architecture in the answer of PROBE.
pub fn ubuntu_system(answer: &str) -> Result<(&str, &'static str)> {
    let [system, machine, id, version] = answer.split_whitespace().collect::<Vec<_>>()[..] else {
        bail!("did not say which system it runs");
    };
    let arch = match machine {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => "",
    };
    if system != "Linux" || id != "ubuntu" || arch.is_empty() || !["24.04", "26.04"].contains(&version) {
        bail!("runs {id} {version} ({system}). From here the app can only be installed on Ubuntu 24.04 and 26.04 and on Windows; install the package for that system there yourself");
    }
    Ok((version, arch))
}

fn check_digest(digest: &str) -> Result<()> {
    if digest.len() != 64 || !digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        bail!("invalid package checksum");
    }
    Ok(())
}

impl Backend {
    /// Installs the command-line tool or the Desktop on a computer that does
    /// not have it. With the product "installed" it updates what is there, for
    /// a version too old to be asked. The release is verified here, so the
    /// other computer needs no access to GitHub for it. Returns the version
    /// that answers afterwards.
    pub(crate) async fn install_on_computer(&self, computer: &str, product: &str) -> Result<String> {
        if !valid(computer) {
            bail!(BAD_ADDRESS);
        }
        if !["cli", "desktop", "installed"].contains(&product) {
            bail!("choose the command-line tool or the desktop app");
        }
        let work = async {
            let probed = self.run_on(computer, PROBE, Stdio::null()).await.1;
            if probed.is_err() || self.is_windows(computer) {
                let windows = self.run_on(computer, &powershell(WINDOWS_PROBE), Stdio::null()).await.0;
                if let Some(arch) = windows_arch(&windows) {
                    let folder = tempfile::Builder::new().prefix("ghrunner-install-").tempdir()?;
                    let release = download_for_windows(VERSION, arch, folder.path()).await?;
                    let digest = release.artifact.map(|a| a.sha256).unwrap_or_default();
                    self.send_installer(computer, Path::new(&release.path), &digest).await?;
                    return self.call_host(&CancellationToken::new(), computer, None, "Version", vec![]).await;
                }
            }
            let system = probed?;
            let (ubuntu, arch) = ubuntu_system(&system).map_err(|e| anyhow!("{computer} {e}"))?;
            let products = if product == "installed" { self.installed_products(computer).await? } else { vec![product.to_owned()] };
            let folder = tempfile::Builder::new().prefix("ghrunner-install-").tempdir()?;
            for product in products {
                let release = download_for_ubuntu(VERSION, &product, ubuntu, arch, folder.path()).await?;
                let digest = release.artifact.map(|a| a.sha256).unwrap_or_default();
                self.send_package(computer, Path::new(&release.path), &digest).await?;
            }
            self.call_host(&CancellationToken::new(), computer, None, "Version", vec![]).await
        };
        crate::within(20 * 60, work).await
    }

    pub(crate) async fn installed_products(&self, computer: &str) -> Result<Vec<String>> {
        let answer = self.run_on(computer, INSTALLED, Stdio::null()).await.1?;
        let products: Vec<_> = answer.split_whitespace().map(Into::into).collect();
        if products.is_empty() {
            bail!("the GitHub Runner Manager on {computer} was not installed from a package, so it can't be updated from here; update it there once");
        }
        Ok(products)
    }

    pub(crate) async fn send_package(&self, computer: &str, package: &Path, digest: &str) -> Result<()> {
        check_digest(digest)?;
        let package = std::fs::File::open(package)?;
        let (answer, outcome) = self.run_on(computer, &INSTALL.replacen("DIGEST", digest, 1), package.into()).await;
        match answer.as_str() {
            "sudo" => bail!("installing on {computer} needs root, or an account that can run sudo without a password"),
            "transfer" => bail!("the package did not reach {computer} completely; nothing was installed. Try again"),
            answer if answer.starts_with("apt ") => bail!("APT on {computer} could not install the package: {}", answer[4..].trim()),
            answer => {
                outcome.map_err(|e| anyhow!("{e:#}. The installation may still finish there; check the connection before trying again"))?;
                if answer != "done" {
                    bail!("the installation on {computer} did not finish");
                }
                Ok(())
            }
        }
    }

    pub(crate) async fn send_installer(&self, computer: &str, installer: &Path, digest: &str) -> Result<()> {
        check_digest(digest)?;
        let installer = std::fs::File::open(installer)?;
        let (answer, outcome) = self.run_on(computer, &powershell(&WINDOWS_INSTALL.replacen("DIGEST", digest, 1)), installer.into()).await;
        match answer.as_str() {
            "done" => Ok(()),
            "transfer" => bail!("the installer did not reach {computer} completely; nothing was installed. Try again"),
            answer if answer.starts_with("installer ") => {
                bail!("the installer on {computer} ended with code {}; close GitHub Runner Manager there and try again", &answer[10..])
            }
            _ => {
                outcome.map_err(|e| anyhow!("{e:#}. The installation may still finish there; check the connection before trying again"))?;
                bail!("the installation on {computer} did not finish")
            }
        }
    }

    /// Runs one of the fixed programs above on another computer. Gives the last
    /// answer it marked, also when it failed.
    pub(crate) async fn run_on(&self, computer: &str, program: &str, input: Stdio) -> (String, Result<String>) {
        let mut child = match start((self.ssh)(computer, program), input) {
            Ok(child) => child,
            Err(e) => return (String::new(), Err(e)),
        };
        let (stdout, stderr) = (child.stdout.take().expect("it is piped"), child.stderr.take().expect("it is piped"));
        let (output, errors) = tokio::join!(beginning(stdout, 64 << 10), beginning(stderr, 8 << 10));
        let answer = output.lines().rev().find_map(|l| l.trim().strip_prefix(MARKER)).unwrap_or_default().to_owned();
        let outcome = match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(answer.clone()),
            Ok(Ok(status)) => Err(connection_error(computer, &errors, status.code(), &status.to_string())),
            Ok(Err(e)) => Err(connection_error(computer, &errors, None, &e.to_string())),
            Err(_) => Err(connection_error(computer, &errors, None, "it stopped answering")),
        };
        (answer, outcome)
    }
}
