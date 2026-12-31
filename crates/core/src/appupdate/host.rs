//! Which package belongs on this computer.
use super::TAG;
use crate::platform;

pub struct Host {
    pub os: &'static str,
    pub arch: &'static str,
    /// The Ubuntu release, or empty on any other system.
    pub ubuntu: String,
}

impl Host {
    pub fn current() -> Host {
        let release = if cfg!(target_os = "linux") { std::fs::read_to_string("/etc/os-release").unwrap_or_default() } else { String::new() };
        Host { os: platform::os(), arch: platform::arch(), ubuntu: ubuntu_release(&release) }
    }

    /// Ubuntu 24.04 has its own DEBs; those for 26.04 have no such mark.
    fn series(&self) -> &'static str {
        if self.os == "linux" && self.ubuntu == "24.04" { "ubuntu2404_" } else { "" }
    }

    /// The platform's name in the signed manifest.
    pub fn key(&self) -> String {
        match (self.series(), self.os) {
            ("", "darwin") => format!("macos_{}", self.arch),
            ("", os) => format!("{os}_{}", self.arch),
            (series, _) => format!("{series}{}", self.arch),
        }
    }

    pub fn package(&self, product: &str, version: &str) -> Option<String> {
        let arch = Some(self.arch).filter(|a| matches!(*a, "amd64" | "arm64"))?;
        let extension = match (self.os, product) {
            ("windows", "portable") => return Some(format!("ghrunner-portable_{version}_windows_{arch}.zip")),
            ("darwin", "desktop") => "dmg",
            ("darwin", "cli") => "tar.gz",
            ("windows", "desktop") => "exe",
            ("windows", "cli") => "zip",
            ("linux", "desktop" | "cli") => "deb",
            _ => return None,
        };
        let system = match self.os {
            "darwin" => "macos_",
            "windows" => "windows_",
            _ => self.series(),
        };
        Some(format!("ghrunner-{product}_{version}_{system}{arch}.{extension}"))
    }

    /// The release tag of a file that has the name of this computer's package.
    pub fn tag_of(&self, name: &str, product: &str) -> Option<String> {
        let version = name.split('_').nth(1)?;
        let tag = format!("v{version}");
        (TAG.is_match(&tag) && self.package(product, version).as_deref() == Some(name)).then_some(tag)
    }

    pub async fn supported(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            let version = tokio::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").kill_on_drop(true).output().await;
            let version = version.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            version.trim().split('.').next().and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v >= 26)
        }
        #[cfg(windows)]
        {
            use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
            use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
            let mut info = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
            // SAFETY: info states its own size.
            unsafe { RtlGetVersion(&mut info) };
            info.dwMajorVersion >= 10 && (self.arch != "arm64" || info.dwBuildNumber >= 22000)
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        matches!(self.ubuntu.as_str(), "26.04" | "24.04")
    }
}

fn ubuntu_release(os_release: &str) -> String {
    let field = |name: &str| os_release.lines().filter_map(|l| l.split_once('=')).rfind(|(key, _)| *key == name).map(|(_, v)| v.trim_matches(['"', '\'']));
    if field("ID") == Some("ubuntu") { field("VERSION_ID").unwrap_or_default().into() } else { String::new() }
}

/// The name and platform of the package for another computer.
pub fn ubuntu_package(version: &str, product: &str, ubuntu: &str, arch: &str) -> Option<(String, String)> {
    let arch = ["amd64", "arm64"].into_iter().find(|a| *a == arch)?;
    if !matches!(ubuntu, "24.04" | "26.04") {
        return None;
    }
    let host = Host { os: "linux", arch, ubuntu: ubuntu.into() };
    Some((host.package(product, version)?, host.key()))
}

/// The installer for another computer, which holds the command-line tool and the Desktop.
pub fn windows_package(version: &str, arch: &str) -> Option<(String, String)> {
    let host = Host { os: "windows", arch: ["amd64", "arm64"].into_iter().find(|a| *a == arch)?, ubuntu: String::new() };
    Some((host.package("desktop", version)?, host.key()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ubuntu_releases_have_their_own_packages() {
        let host = |ubuntu: &str| Host { os: "linux", arch: "amd64", ubuntu: ubuntu.into() };
        for (release, file, platform) in [("26.04", "ghrunner-cli_0.1.0_amd64.deb", "linux_amd64"), ("24.04", "ghrunner-cli_0.1.0_ubuntu2404_amd64.deb", "ubuntu2404_amd64")] {
            let host = host(release);
            assert_eq!(host.package("cli", "0.1.0").unwrap(), file);
            assert_eq!(host.key(), platform);
            assert_eq!(host.tag_of(file, "cli").unwrap(), "v0.1.0");
        }
        assert_eq!(host("24.04").tag_of("ghrunner-cli_0.1.0_amd64.deb", "cli"), None, "the 26.04 package");
        assert_eq!(ubuntu_release("NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"26.04\"\n"), "26.04");
        assert_eq!(ubuntu_release("ID=fedora\nVERSION_ID=45\n"), "");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn only_tested_ubuntu_releases_are_supported() {
        for (release, want) in [("26.04", true), ("24.04", true), ("22.04", false), ("", false)] {
            assert_eq!(Host { os: "linux", arch: "amd64", ubuntu: release.into() }.supported().await, want, "{release}");
        }
    }

    #[test]
    fn package_names() {
        let host = |os, arch| Host { os, arch, ubuntu: String::new() };
        assert_eq!(host("darwin", "arm64").package("desktop", "0.1.0-alpha.2").unwrap(), "ghrunner-desktop_0.1.0-alpha.2_macos_arm64.dmg");
        assert_eq!(host("windows", "arm64").package("desktop", "0.1.0-alpha.2").unwrap(), "ghrunner-desktop_0.1.0-alpha.2_windows_arm64.exe");
        assert_eq!(host("linux", "arm").package("cli", "0.1.0-alpha.2"), None);
        assert_eq!(host("linux", "amd64").package("portable", "0.1.0"), None);
        for (file, tag) in [
            ("ghrunner-cli_0.1.0-alpha.1_macos_arm64.tar.gz", Some("v0.1.0-alpha.1")),
            ("ghrunner-cli_0.1.0_macos_arm64.tar.gz", Some("v0.1.0")),
            ("ghrunner-desktop_0.1.0_macos_arm64.dmg", None),
            ("ghrunner-cli_0.1.0_macos_amd64.tar.gz", None),
            ("ghrunner-cli_00.1.0_macos_arm64.tar.gz", None),
            ("ghrunner-cli_0.1.0_macos_arm64.tar.gz.exe", None),
        ] {
            assert_eq!(host("darwin", "arm64").tag_of(file, "cli").as_deref(), tag, "{file}");
        }
    }

    #[test]
    fn packages_for_another_computer() {
        let named = |name: &str, platform: &str| Some((name.to_owned(), platform.to_owned()));
        assert_eq!(ubuntu_package("1.2.3", "cli", "26.04", "amd64"), named("ghrunner-cli_1.2.3_amd64.deb", "linux_amd64"));
        assert_eq!(ubuntu_package("1.2.3", "desktop", "24.04", "arm64"), named("ghrunner-desktop_1.2.3_ubuntu2404_arm64.deb", "ubuntu2404_arm64"));
        for (product, ubuntu, arch) in [("cli", "22.04", "amd64"), ("portable", "26.04", "amd64"), ("cli", "26.04", "riscv64")] {
            assert_eq!(ubuntu_package("1.2.3", product, ubuntu, arch), None);
        }
    }
}
