//! Finds, downloads and verifies official toolchain builds and lays them out
//! in the GitHub Actions tool cache, where actions/setup-* find them without
//! downloading.
mod catalogs;

use crate::archive::{Kind, Member, Tree, read_tar_gz, read_zip, safe_path};
use crate::task;
use crate::web::{Redirects, TooLong, Web, on_hosts, read_limited, save};
use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::digest::{Algorithm, SHA256, SHA512};
use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

const MAX_INDEX: usize = 64 << 20;
const MAX_ARCHIVE: u64 = 2 << 30;
const MAX_ENTRY: u64 = 1 << 30;
const MAX_EXPANDED: u64 = 8 << 30;
const MAX_ENTRIES: usize = 500_000;

/// One verified download of a toolchain version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    pub tool: String,
    /// As the tool cache names it.
    pub version: String,
    /// x64 or arm64, as the tool cache names it.
    pub arch: String,
    pub url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha512: String,
    /// 0: unknown, the digest still decides.
    #[serde(skip_serializing_if = "is_zero")]
    pub size: u64,
    /// tar.gz or zip.
    pub format: String,
    /// Leading folders to drop.
    pub strip: usize,
    /// Hosts the download may use, redirects included.
    #[serde(skip)]
    pub hosts: &'static [&'static str],
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The computer a toolchain is for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Platform {
    pub os: String,
    pub arch: String,
    /// Linux only: VERSION_ID when the distribution is Ubuntu.
    pub ubuntu: String,
}

/// The supported toolchains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Dotnet,
    Go,
    Java,
    Node,
    Python,
}

impl Tool {
    /// In the order names are shown.
    pub const ALL: [Tool; 5] = [Tool::Dotnet, Tool::Go, Tool::Java, Tool::Node, Tool::Python];

    pub fn lookup(name: &str) -> Result<Tool> {
        Tool::ALL.into_iter().find(|t| t.name() == name).ok_or_else(|| {
            let names: Vec<_> = Tool::ALL.iter().map(|t| t.name()).collect();
            anyhow!("unknown toolchain {name:?}; choose {}", names.join(", "))
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Dotnet => "dotnet",
            Tool::Go => "go",
            Tool::Java => "java",
            Tool::Node => "node",
            Tool::Python => "python",
        }
    }

    /// The folder name in the tool cache.
    pub fn cache_name(self) -> &'static str {
        match self {
            Tool::Java => "Java_Temurin-Hotspot_jdk",
            Tool::Python => "Python",
            other => other.name(),
        }
    }

    pub async fn versions(self, platform: &Platform) -> Result<Vec<String>> {
        self.versions_from(&Web::new()?, platform).await
    }

    pub async fn resolve(self, spec: &str, platform: &Platform) -> Result<Artifact> {
        self.resolve_from(&Web::new()?, spec, platform).await
    }

    /// The program, relative to the version folder, whose version output
    /// proves the install works.
    pub fn binary(self, platform: &Platform) -> (&'static str, &'static [&'static str]) {
        let windows = platform.os == "windows";
        match self {
            Tool::Dotnet => (if windows { "dotnet.exe" } else { "dotnet" }, &["--version"]),
            Tool::Go => (if windows { "bin/go.exe" } else { "bin/go" }, &["version"]),
            Tool::Java if platform.os == "darwin" => ("Contents/Home/bin/java", &["-version"]),
            Tool::Java => (if windows { "bin/java.exe" } else { "bin/java" }, &["-version"]),
            Tool::Node => (if windows { "node.exe" } else { "bin/node" }, &["--version"]),
            Tool::Python => (if windows { "python.exe" } else { "bin/python3" }, &["--version"]),
        }
    }
}

fn cache_arch(arch: &str) -> Result<&'static str> {
    match arch {
        "amd64" => Ok("x64"),
        "arm64" => Ok("arm64"),
        _ => bail!("no toolchain builds for {arch}"),
    }
}

/// Whether version satisfies spec: exact, or a prefix of whole components
/// ("22" and "22.1" match "22.1.3").
pub fn matches(version: &str, spec: &str) -> bool {
    let spec = spec.trim();
    let spec = spec.strip_prefix('v').unwrap_or(spec);
    spec.is_empty() || spec == "latest" || version.strip_prefix(spec).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Rejects specs that could not name a version.
pub fn valid_spec(spec: &str) -> Result<()> {
    let spec = spec.strip_prefix('v').unwrap_or(spec);
    let number = |part: &str| (1..=9).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    // An exact Java version names its build too, such as 21.0.5-11.0.LTS.
    let (version, build) = spec.split_once('-').map_or((spec, None), |(version, build)| (version, Some(build)));
    let built = build.is_none_or(|build| build.split('.').all(|part| (1..=12).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())));
    if !matches!(spec, "" | "latest" | "lts") && !(version.split('.').all(number) && built) {
        bail!("version {spec:?}: use latest, lts (Node) or numbers like 22, 22.1 or 22.1.3");
    }
    Ok(())
}

/// Orders versions by their numeric components.
pub fn compare(a: &str, b: &str) -> Ordering {
    fn numbers(v: &str) -> impl Iterator<Item = u64> {
        v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(u64::MAX))
    }
    let (mut a, mut b) = (numbers(a), numbers(b));
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (x, y) => match x.unwrap_or(0).cmp(&y.unwrap_or(0)) {
                Ordering::Equal => {}
                different => return different,
            },
        }
    }
}

/// The highest version among candidates that matches spec.
fn newest<'a>(candidates: impl IntoIterator<Item = &'a String>, spec: &str) -> Result<&'a String> {
    candidates.into_iter().filter(|v| matches(v, spec)).max_by(|a, b| compare(a, b)).with_context(|| format!("no published version matches {spec:?}"))
}

fn sort_desc(mut versions: Vec<String>) -> Vec<String> {
    versions.sort_by(|a, b| compare(b, a));
    versions.dedup();
    versions
}

fn redirects<'a>(allowed: &'a (dyn Fn(&Url) -> bool + Sync)) -> Redirects<'a> {
    Redirects { limit: 5, allowed, refusal: "download redirected outside the publisher's hosts" }
}

async fn get(web: &Web, address: &str, hosts: &[&str], limit: usize) -> Result<Vec<u8>> {
    let allowed = |u: &Url| on_hosts(u, hosts);
    let Some(url) = Url::parse(address).ok().filter(allowed) else {
        bail!("refusing to read {address}: not a publisher host");
    };
    let host = url.host_str().unwrap_or_default();
    let response = web
        .get(&url, HeaderMap::new(), Duration::from_secs(120), &redirects(&allowed))
        .await
        .with_context(|| format!("reading {host}"))?;
    if response.status() != StatusCode::OK {
        bail!("{host}{} returned HTTP {}", url.path(), response.status().as_u16());
    }
    match read_limited(response, limit).await? {
        (data, true) => Ok(data),
        _ => bail!("{host} sent more than expected"),
    }
}

async fn get_json<T: DeserializeOwned>(web: &Web, address: &str, hosts: &[&str]) -> Result<T> {
    crate::json::decode(&get(web, address, hosts, MAX_INDEX).await?).map_err(|_| anyhow!("unreadable index from {address}"))
}

/// Saves an artifact into dir and checks its size and digest. A file that
/// does not match is deleted.
pub async fn download(artifact: &Artifact, dir: &Path) -> Result<PathBuf> {
    download_from(&Web::new()?, artifact, dir).await
}

async fn download_from(web: &Web, a: &Artifact, dir: &Path) -> Result<PathBuf> {
    let (algorithm, want): (&'static Algorithm, &str) = match (a.sha512.len(), a.sha256.len()) {
        (128, _) => (&SHA512, &a.sha512),
        (_, 64) => (&SHA256, &a.sha256),
        _ => bail!("refusing to download {} {}: the publisher gave no digest", a.tool, a.version),
    };
    let mismatch = || anyhow!("{} {} does not match the size and digest its publisher gives; nothing was installed", a.tool, a.version);
    let allowed = |u: &Url| on_hosts(u, a.hosts);
    let Some(url) = Url::parse(&a.url).ok().filter(allowed) else {
        bail!("refusing to download from {}", a.url);
    };
    let response = web
        .get(&url, HeaderMap::new(), Duration::from_secs(30 * 60), &redirects(&allowed))
        .await
        .map_err(|_| anyhow!("downloading {} {} failed", a.tool, a.version))?;
    if response.status() != StatusCode::OK {
        bail!("downloading {} {} returned HTTP {}", a.tool, a.version, response.status().as_u16());
    }
    let limit = if a.size > 0 { a.size } else { MAX_ARCHIVE };
    let mut file = tempfile::Builder::new().prefix(".download-").tempfile_in(dir)?;
    let (size, digest) = save(response, &mut file, limit, algorithm).await.map_err(|e| if e.is::<TooLong>() { mismatch() } else { e })?;
    let digest: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if (a.size > 0 && size != a.size) || !digest.eq_ignore_ascii_case(want) {
        return Err(mismatch());
    }
    Ok(file.into_temp_path().keep()?)
}

/// Unpacks a verified archive into the new folder dest. Every path stays
/// inside dest; links must point inside it too.
pub fn extract(stop: &CancellationToken, archive: &Path, format: &str, strip: usize, dest: &Path) -> Result<()> {
    let tree = Tree::create(dest, 0o755)?;
    let mut extractor = Extractor { stop, tree: &tree, strip, expanded: 0, count: 0 };
    let result = match format {
        "tar.gz" => read_tar_gz(archive, &mut |m, data| extractor.member(m, data, 0)),
        "zip" => read_zip(archive, &mut |m, data| extractor.member(m, data, 0o644)),
        _ => Err(anyhow!("unsupported archive format {format:?}")),
    };
    drop(tree); // Windows cannot delete a folder that is still open
    result.map_err(|e| match std::fs::remove_dir_all(dest) {
        Ok(()) => e,
        Err(cleanup) => anyhow!("{e:#}\nremoving the partial extraction: {cleanup}"),
    })
}

struct Extractor<'a> {
    stop: &'a CancellationToken,
    tree: &'a Tree,
    strip: usize,
    expanded: u64,
    count: usize,
}

impl Extractor<'_> {
    /// The archive path without its leading folders, or None to skip it.
    fn local(&self, name: &str) -> Result<Option<PathBuf>> {
        let name = name.replace('\\', "/");
        let name = name.strip_prefix("./").unwrap_or(&name);
        let name = name.strip_suffix('/').unwrap_or(name);
        if matches!(name, "" | ".") {
            return Ok(None);
        }
        if !safe_path(name) {
            bail!("unsafe archive path {name:?}");
        }
        let path: PathBuf = name.split('/').skip(self.strip).collect();
        Ok(Some(path).filter(|p| !p.as_os_str().is_empty()))
    }

    fn member(&mut self, member: Member, data: &mut dyn Read, extra_mode: u32) -> Result<()> {
        self.count += 1;
        self.expanded = self.expanded.saturating_add(member.size);
        if member.size > MAX_ENTRY || self.expanded > MAX_EXPANDED || self.count > MAX_ENTRIES {
            bail!("archive expands beyond the size limits");
        }
        task::check(self.stop)?;
        let Some(name) = self.local(&member.name)? else { return Ok(()) };
        match member.kind {
            Kind::Dir => self.tree.dirs(&name),
            Kind::File => {
                // Never group- or world-writable.
                let mode = (member.mode | extra_mode) & 0o755 | 0o600;
                if !self.tree.file(&name, mode, data, member.size)? {
                    bail!("archive member {} has the wrong size", name.display());
                }
                Ok(())
            }
            Kind::Symlink(target) => {
                if !stays_inside(&name, &target) {
                    bail!("archive link {} points outside the toolchain", name.display());
                }
                self.tree.symlink(&target, &name)
            }
            Kind::Hardlink(target) => match self.local(&target)? {
                Some(target) => self.tree.hardlink(&target, &name),
                None => Ok(()),
            },
            Kind::Metadata => Ok(()),
            Kind::Other => bail!("archive member {} has an unsupported type", member.name),
        }
    }
}

/// Whether a link's target resolves inside the tree.
fn stays_inside(link: &Path, target: &str) -> bool {
    if target.starts_with(['/', '\\']) || Path::new(target).is_absolute() || target.contains('\0') {
        return false;
    }
    let mut depth = link.components().count() - 1;
    target.split('/').all(|part| match part {
        "" | "." => true,
        ".." => {
            let up = depth > 0;
            depth = depth.saturating_sub(1);
            up
        }
        _ => {
            depth += 1;
            true
        }
    })
}

#[cfg(test)]
mod tests;
