//! Downloads published, pinned GitHub Actions runner packages.
use crate::archive::{Kind, Member, Tree, read_tar_gz, read_zip, safe_path};
use crate::task;
use crate::web::{NO_REDIRECTS, Offsite, Redirects, TooLong, Web, on_hosts, read_limited, save};
use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::digest::SHA256;
use jiff::Timestamp;
use regex::Regex;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use serde::Deserialize;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

pub const VERSION: &str = "2.339.1";

const MAX_ENTRIES: usize = 40000;
const MAX_ENTRY: u64 = 512 << 20;
const MAX_BUNDLE: u64 = 2 << 30;
const RELEASES: &str = "https://api.github.com/repos/actions/runner/releases";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub version: String,
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// These sizes and digests are from the official actions/runner v2.339.1 release.
const PACKAGES: [(&str, &str, &str, u64, &str); 6] = [
    ("linux", "amd64", "linux-x64", 142750439, "54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f"),
    ("linux", "arm64", "linux-arm64", 93126792, "e281e58381a03c67a5f4387b0323ac57c879e24872a46e14570b1ef0690f49d0"),
    ("darwin", "amd64", "osx-x64", 90205283, "f959dbe3ace5e5a606cddbdd3ea71f0fedaffcb9b65e1d1e12732a4282287c35"),
    ("darwin", "arm64", "osx-arm64", 87173018, "7858ee3f0b31047857e4d2a5ab1858ac57dc585152033cc3c806434376826962"),
    ("windows", "amd64", "win-x64", 74973562, "f9db00513c1fd98332b2a58c3a4ddc9598074e90f729f465c71a3057048ec54d"),
    ("windows", "arm64", "win-arm64", 69834229, "98e8d2782cdd2eb0738d58c721df71dd27bc2fd291c2fc322420d982424f4541"),
];

/// Reads a SHA-256 written as 64 hex digits.
pub(crate) fn sha256(hex: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    for (byte, digits) in out.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
    }
    Some(out)
}

fn asset_name(os: &str, platform: &str, version: &str) -> String {
    format!("actions-runner-{platform}-{version}{}", if os == "windows" { ".zip" } else { ".tar.gz" })
}

pub fn for_platform(os: &str, arch: &str) -> Result<Asset> {
    let Some((_, _, platform, size, digest)) = PACKAGES.iter().find(|p| p.0 == os && p.1 == arch) else {
        bail!("no pinned runner package for {os}/{arch}");
    };
    Ok(Asset {
        version: VERSION.into(),
        name: asset_name(os, platform, VERSION),
        size: *size,
        sha256: sha256(digest).context("invalid pinned runner digest")?,
    })
}

/// Saves the pinned asset in a new private folder under parent. A path is
/// returned only after verification.
pub async fn download(parent: &Path, os: &str, arch: &str) -> Result<PathBuf> {
    download_asset(&Web::new()?, parent, &for_platform(os, arch)?, RETRY).await
}

const RETRY: Duration = Duration::from_secs(2);

async fn download_asset(web: &Web, parent: &Path, asset: &Asset, retry: Duration) -> Result<PathBuf> {
    const UNEXPECTED: &str = "runner archive does not match its pinned size and SHA-256";
    let url = Url::parse(&format!("https://github.com/actions/runner/releases/download/v{}/{}", asset.version, asset.name))?;
    let redirects = Redirects {
        limit: 3,
        allowed: &|u| on_hosts(u, &["release-assets.githubusercontent.com", "objects.githubusercontent.com"]),
        refusal: "runner download redirected outside the allowed GitHub release hosts",
    };
    // A dropped connection or a GitHub server error is retried; a refused
    // redirect or any other answer is final.
    let mut attempt = 1;
    let response = loop {
        let result = web.get(&url, HeaderMap::new(), Duration::from_secs(300), &redirects).await;
        let failure = match result {
            Ok(response) if response.status() == StatusCode::OK => break response,
            Ok(response) => {
                let status = response.status();
                let error = anyhow!("runner download returned HTTP {}", status.as_u16());
                if !status.is_server_error() {
                    return Err(error);
                }
                error
            }
            Err(e) if e.is::<Offsite>() => return Err(e.context("runner download request failed")),
            Err(e) => e.context("runner download request failed"),
        };
        if attempt == 3 {
            return Err(failure);
        }
        tokio::time::sleep(retry * attempt).await;
        attempt += 1;
    };
    if response.content_length().is_some_and(|n| n != asset.size) {
        bail!("runner archive has an unexpected download size");
    }
    let dir = tempfile::Builder::new().prefix("ghrunner-package-").tempdir_in(parent)?;
    let mut file = tempfile::Builder::new().prefix(".partial-").tempfile_in(dir.path())?;
    let (size, digest) = save(response, &mut file, asset.size, &SHA256).await.map_err(|e| if e.is::<TooLong>() { anyhow!(UNEXPECTED) } else { e })?;
    if size != asset.size || digest != asset.sha256 {
        bail!(UNEXPECTED);
    }
    file.persist_noclobber(dir.path().join(&asset.name))?;
    Ok(dir.keep().join(&asset.name))
}

/// Downloads the pinned asset, prepares a private runner folder and checks for
/// the required runner files. It does not run extracted files.
pub async fn stage(parent: &Path, os: &str, arch: &str) -> Result<PathBuf> {
    stage_asset(parent, &for_platform(os, arch)?, os).await
}

/// stage for a verified asset of any version (see release).
pub async fn stage_asset(parent: &Path, asset: &Asset, os: &str) -> Result<PathBuf> {
    let archive = download_asset(&Web::new()?, parent, asset, RETRY).await?;
    let windows = os == "windows";
    task::blocking(move |stop| {
        let dir = archive.parent().context("the runner archive has no folder")?;
        let bundle = dir.join("runner");
        let result = extract(stop, &archive, &bundle, windows).and_then(|()| Ok(std::fs::remove_file(&archive)?));
        if let Err(e) = result {
            return Err(match std::fs::remove_dir_all(dir) {
                Ok(()) => e,
                Err(cleanup) => anyhow!("{e:#}\n{cleanup}"),
            });
        }
        Ok(bundle)
    })
    .await
}

/// Leaves nothing behind when it fails.
fn extract(stop: &CancellationToken, archive: &Path, destination: &Path, windows: bool) -> Result<()> {
    let tree = Tree::create(destination, 0o700)?;
    let result = fill(stop, archive, &tree, windows);
    drop(tree); // Windows cannot delete a folder that is still open
    if result.is_err() {
        let _ = std::fs::remove_dir_all(destination);
    }
    result
}

fn fill(stop: &CancellationToken, archive: &Path, tree: &Tree, windows: bool) -> Result<()> {
    let mut extractor = Extractor { stop, tree, entries: HashSet::new(), expanded: 0 };
    let programs = if windows {
        read_zip(archive, &mut |m, data| extractor.zip(m, data))?;
        ["config.cmd", "run.cmd", "bin/Runner.Listener.exe"]
    } else {
        read_tar_gz(archive, &mut |m, data| extractor.tar(m, data))?;
        ["config.sh", "run.sh", "bin/Runner.Listener"]
    };
    for name in programs {
        if !tree.has_program(name, !windows) {
            bail!("runner package is missing required file {name}");
        }
    }
    Ok(())
}

struct Extractor<'a> {
    stop: &'a CancellationToken,
    tree: &'a Tree,
    entries: HashSet<String>,
    expanded: u64,
}

impl Extractor<'_> {
    fn tar(&mut self, mut member: Member, data: &mut dyn Read) -> Result<()> {
        if let Some(rest) = member.name.strip_prefix("./") {
            member.name = rest.into();
        }
        match &member.kind {
            Kind::Dir if matches!(member.name.as_str(), "" | ".") => Ok(()),
            Kind::Dir | Kind::File => self.entry(member, data),
            Kind::Symlink(target) if optional_node_alias(&member.name, target) => Ok(()),
            Kind::Symlink(_) => bail!("runner archive contains an unexpected symbolic link {:?}", member.name),
            _ => bail!("runner archive contains an unsupported member {:?}", member.name),
        }
    }

    fn zip(&mut self, member: Member, data: &mut dyn Read) -> Result<()> {
        if member.size > MAX_ENTRY {
            bail!("runner archive member exceeds size limit");
        }
        if member.reparse {
            bail!("runner archive contains a reparse point");
        }
        self.entry(member, data)
    }

    fn entry(&mut self, member: Member, data: &mut dyn Read) -> Result<()> {
        task::check(self.stop)?;
        let is_dir = matches!(member.kind, Kind::Dir);
        let name = if is_dir { member.name.strip_suffix('/').unwrap_or(&member.name) } else { &member.name };
        if !safe_path(name) {
            bail!("unsafe runner archive path {name:?}");
        }
        if !self.entries.insert(name.to_lowercase()) {
            bail!("duplicate runner archive path {name:?}");
        }
        self.expanded = self.expanded.saturating_add(member.size);
        if self.entries.len() > MAX_ENTRIES || member.size > MAX_ENTRY || self.expanded > MAX_BUNDLE {
            bail!("runner archive exceeds extraction limits");
        }
        if is_dir {
            return self.tree.dirs(Path::new(name));
        }
        if !matches!(member.kind, Kind::File) {
            bail!("runner archive member is not a regular file {name:?}");
        }
        if !self.tree.file(Path::new(name), 0o600 | member.mode & 0o100, data, member.size)? {
            bail!("runner archive member has an unexpected size");
        }
        Ok(())
    }
}

/// Links the runner does not need, which are left out.
fn optional_node_alias(name: &str, target: &str) -> bool {
    let tool = name.strip_prefix("externals/node20/bin/").or_else(|| name.strip_prefix("externals/node24/bin/"));
    let expected = match tool {
        Some("corepack") => "../lib/node_modules/corepack/dist/corepack.js",
        Some("npm") => "../lib/node_modules/npm/bin/npm-cli.js",
        Some("npx") => "../lib/node_modules/npm/bin/npx-cli.js",
        _ => return false,
    };
    target == expected
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Release {
    tag_name: String,
    body: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAsset>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ReleaseAsset {
    name: String,
    size: u64,
}

fn valid_version(version: &str) -> bool {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}$").unwrap());
    VERSION.is_match(version)
}

async fn fetch_release(web: &Web, path: &str) -> Result<Release> {
    let headers = HeaderMap::from_iter([(ACCEPT, HeaderValue::from_static("application/vnd.github+json"))]);
    let response = web.get(&Url::parse(&format!("{RELEASES}{path}"))?, headers, Duration::from_secs(30), &NO_REDIRECTS).await?;
    let status = response.status();
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    if status == StatusCode::NOT_FOUND {
        bail!("no such actions/runner release");
    }
    if matches!(status, StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS) && header("X-RateLimit-Remaining") == "0" {
        let reset = header("X-RateLimit-Reset").parse().ok().and_then(|s| Timestamp::from_second(s).ok());
        let until = reset.map(|t| t.strftime(" until %H:%M UTC").to_string()).unwrap_or_default();
        bail!("GitHub's limit for release lookups from this network address is used up{until}; nothing was changed, try again then");
    }
    if status != StatusCode::OK {
        bail!("actions/runner release lookup returned HTTP {}", status.as_u16());
    }
    let (body, _) = read_limited(response, 4 << 20).await?;
    let release: Release = crate::json::decode(&body).map_err(|_| anyhow!("unreadable actions/runner release metadata"))?;
    if release.draft || release.prerelease {
        bail!("that actions/runner release is a draft or prerelease");
    }
    Ok(release)
}

/// The newest published actions/runner version.
pub async fn latest() -> Result<String> {
    let release = fetch_release(&Web::new()?, "/latest").await?;
    let version = release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name);
    if !valid_version(version) {
        bail!("the latest actions/runner release has an unexpected tag");
    }
    Ok(version.into())
}

/// Describes the official package of version for a platform. The pinned
/// version uses the digest compiled into this program; any other version uses
/// the SHA-256 that actions/runner publishes in that release's notes, read
/// over HTTPS from GitHub, and the asset size GitHub lists.
pub async fn release(version: &str, os: &str, arch: &str) -> Result<Asset> {
    if version.is_empty() || version == VERSION {
        return for_platform(os, arch);
    }
    release_asset(&Web::new()?, version, os, arch).await
}

async fn release_asset(web: &Web, version: &str, os: &str, arch: &str) -> Result<Asset> {
    if !valid_version(version) {
        bail!("runner version must look like 2.338.2");
    }
    let Some((_, _, platform, _, _)) = PACKAGES.iter().find(|p| p.0 == os && p.1 == arch) else {
        bail!("no runner package for {os}/{arch}");
    };
    let release = fetch_release(web, &format!("/tags/v{version}")).await?;
    let marker = Regex::new(&format!(r"<!-- BEGIN SHA {platform} -->\s*([0-9a-fA-F]{{64}})\s*<!-- END SHA {platform} -->"))?;
    let Some(digest) = marker.captures(&release.body).and_then(|m| sha256(&m[1])) else {
        bail!("release v{version} publishes no SHA-256 for {platform}; it cannot be verified");
    };
    let name = asset_name(os, platform, version);
    let size = release.assets.iter().rfind(|a| a.name == name).map_or(0, |a| a.size);
    if size == 0 || size > MAX_BUNDLE {
        bail!("release v{version} has no usable {name} asset");
    }
    Ok(Asset { version: version.into(), name, size, sha256: digest })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::{Item, tar_gz};
    use crate::testserver::{Reply, Server, reply};
    use std::fs;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tar::EntryType;

    const PAYLOAD: &str = "synthetic release bytes";

    fn asset() -> Asset {
        let digest = aws_lc_rs::digest::digest(&SHA256, PAYLOAD.as_bytes());
        Asset { version: VERSION.into(), name: "test.tar.gz".into(), size: PAYLOAD.len() as u64, sha256: digest.as_ref().try_into().unwrap() }
    }

    #[tokio::test]
    async fn verified_downloads() {
        const CDN: &str = "https://release-assets.githubusercontent.com/example";
        for (name, body, redirect, ok) in [
            ("exact asset", PAYLOAD, "", true),
            ("official CDN redirect", PAYLOAD, CDN, true),
            ("corrupt digest", "replaced release bytes!", "", false),
            ("truncated transfer", "short", "", false),
            ("excess length", "synthetic release bytesextra", "", false),
            ("off-site redirect", PAYLOAD, "https://untrusted.example/runner", false),
            ("downgrade redirect", PAYLOAD, "http://release-assets.githubusercontent.com/runner", false),
            ("other port", PAYLOAD, "https://release-assets.githubusercontent.com:8443/runner", false),
        ] {
            let server = Server::start(move |r| {
                if !redirect.is_empty() && r.header("x-url").starts_with("https://github.com/") {
                    return Reply(302, vec![("Location", redirect.into())], String::new());
                }
                reply(200, body)
            })
            .await;
            let parent = tempfile::tempdir().unwrap();
            let result = download_asset(&Web::to(&server), parent.path(), &asset(), Duration::ZERO).await;
            assert_eq!(result.is_ok(), ok, "{name}: {result:?}");
            match result {
                Ok(path) => {
                    assert_eq!(fs::read_to_string(&path).unwrap(), PAYLOAD);
                    assert_eq!(path.file_name().unwrap(), "test.tar.gz");
                }
                Err(_) => assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0, "{name} left files"),
            }
            let seen = server.requests();
            assert_eq!(seen[0].header("x-url"), format!("https://github.com/actions/runner/releases/download/v{VERSION}/test.tar.gz"));
            assert!(seen.iter().all(|r| r.header("authorization").is_empty() && !r.header("x-url").contains("untrusted")));
        }
    }

    #[tokio::test]
    async fn download_retries_transient_failures() {
        // Status 0 drops the connection.
        for (name, answers, calls, failure) in [
            ("dropped connection", vec![0, 200], 2, ""),
            ("server errors", vec![502, 502, 502, 200], 3, "HTTP 502"),
            ("off-site redirect", vec![302, 200], 1, "outside the allowed"),
            ("not found", vec![404, 200], 1, "HTTP 404"),
        ] {
            let count = AtomicUsize::new(0);
            let server = Server::start(move |_| match answers[count.fetch_add(1, Ordering::SeqCst)] {
                200 => reply(200, PAYLOAD),
                302 => Reply(302, vec![("Location", "https://untrusted.example/x?sig=secret".into())], String::new()),
                status => reply(status, ""),
            })
            .await;
            let parent = tempfile::tempdir().unwrap();
            let result = download_asset(&Web::to(&server), parent.path(), &asset(), Duration::ZERO).await;
            assert_eq!(server.requests().len(), calls, "{name}");
            let error = result.err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(error.is_empty() == failure.is_empty() && error.contains(failure), "{name}: {error}");
            assert!(!error.contains("https://") && !error.contains("sig=") && !error.contains("127.0.0.1"), "the error shows a URL: {error}");
        }
    }

    fn unpack(items: &[Item]) -> (tempfile::TempDir, Result<()>) {
        let dir = tempfile::tempdir().unwrap();
        let archive = tar_gz(dir.path(), items);
        let result = extract(&CancellationToken::new(), &archive, &dir.path().join("bundle"), false);
        (dir, result)
    }

    const RUNNER: [Item; 3] =
        [Item("./bin/Runner.Listener", EntryType::Regular, "x"), Item("config.sh", EntryType::Regular, ""), Item("run.sh", EntryType::Regular, "")];

    #[test]
    fn tar_extraction_rejects_unsafe_entries() {
        for bad in [
            Item("../escape", EntryType::Regular, ""),
            Item("/escape", EntryType::Regular, ""),
            Item("a/../escape", EntryType::Regular, ""),
            Item("file:stream", EntryType::Regular, ""),
            Item("RUN.sh", EntryType::Regular, ""),
            Item("link", EntryType::Link, "config.sh"),
            Item("link", EntryType::Symlink, "../../escape"),
            Item("externals/node24/bin/npm", EntryType::Symlink, "../../escape"),
            Item("pipe", EntryType::Fifo, ""),
        ] {
            let name = bad.0;
            let [a, b, c] = RUNNER;
            let (dir, result) = unpack(&[a, b, c, bad]);
            assert!(result.is_err(), "extracted {name}");
            assert!(!dir.path().join("bundle").exists(), "{name} left staging data");
        }
    }

    #[test]
    fn tar_extraction_leaves_the_optional_alias_out() {
        let [a, b, c] = RUNNER;
        let alias = Item("externals/node24/bin/npm", EntryType::Symlink, "../lib/node_modules/npm/bin/npm-cli.js");
        let (dir, result) = unpack(&[Item("./", EntryType::Directory, ""), a, b, c, alias]);
        result.unwrap();
        assert!(dir.path().join("bundle/bin/Runner.Listener").exists());
        assert!(dir.path().join("bundle/externals/node24/bin/npm").symlink_metadata().is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| fs::metadata(dir.path().join(p)).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode("bundle"), mode("bundle/bin"), mode("bundle/run.sh")), (0o700, 0o700, 0o700));
        }
        assert!(unpack(&RUNNER[..2]).1.unwrap_err().to_string().contains("missing required file run.sh"));
    }

    #[test]
    fn a_cancelled_extraction_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let archive = tar_gz(dir.path(), &RUNNER);
        let stop = CancellationToken::new();
        stop.cancel();
        assert!(extract(&stop, &archive, &dir.path().join("bundle"), false).is_err());
        assert!(!dir.path().join("bundle").exists());
    }

    #[test]
    fn zip_extraction_keeps_the_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("runner.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        for name in ["bin/Runner.Listener.exe", "config.cmd", "run.cmd"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"fixture").unwrap();
        }
        zip.finish().unwrap();
        extract(&CancellationToken::new(), &archive, &dir.path().join("bundle"), true).unwrap();
        assert_eq!(fs::read(dir.path().join("bundle/bin/Runner.Listener.exe")).unwrap(), b"fixture");
    }

    #[tokio::test]
    async fn release_reads_the_published_digest() {
        let sha = "a".repeat(64);
        let body = format!(
            r#"{{"tag_name":"v2.340.0","body":"notes\n<!-- BEGIN SHA linux-x64 -->{sha}<!-- END SHA linux-x64 -->","assets":[{{"name":"actions-runner-linux-x64-2.340.0.tar.gz","size":123}}]}}"#
        );
        let server = Server::start(move |_| reply(200, body.clone())).await;
        let web = Web::to(&server);
        let asset = release_asset(&web, "2.340.0", "linux", "amd64").await.unwrap();
        assert_eq!(server.requests()[0].header("x-url"), format!("{RELEASES}/tags/v2.340.0"));
        assert_eq!((asset.size, asset.version.as_str(), asset.sha256), (123, "2.340.0", [0xaa; 32]));
        assert_eq!(asset.name, "actions-runner-linux-x64-2.340.0.tar.gz");
        assert!(release_asset(&web, "2.340.0", "darwin", "arm64").await.is_err(), "no published digest");
        assert!(release_asset(&web, "2.340.0; rm", "linux", "amd64").await.is_err());
        assert_eq!(server.requests().len(), 2, "a malformed version reached GitHub");
    }

    #[tokio::test]
    async fn release_names_githubs_rate_limit() {
        // The reset time is 2026-12-06 12:34 UTC.
        for (headers, want) in [
            (vec![("X-RateLimit-Remaining", "0".to_string()), ("X-RateLimit-Reset", "1796560440".to_string())], "used up until 12:34 UTC; nothing was changed"),
            (vec![], "HTTP 403"),
        ] {
            let server = Server::start(move |_| Reply(403, headers.clone(), "{}".into())).await;
            let error = release_asset(&Web::to(&server), "2.340.0", "linux", "amd64").await.unwrap_err().to_string();
            assert!(error.contains(want), "{error}");
        }
    }

    #[test]
    fn every_pinned_package_is_usable() {
        for (os, arch, ..) in PACKAGES {
            assert!(for_platform(os, arch).unwrap().name.contains(VERSION));
        }
        assert_eq!(for_platform("linux", "386").unwrap_err().to_string(), "no pinned runner package for linux/386");
    }
}
