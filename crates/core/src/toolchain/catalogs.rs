//! Where each toolchain's publisher lists its builds.
use super::{Artifact, Platform, Tool, cache_arch, compare, get, get_json, matches, newest, sort_desc};
use crate::web::Web;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use url::Url;
use url::form_urlencoded::byte_serialize;

const NODE: &str = "https://nodejs.org/dist";
const GO_INDEX: &str = "https://go.dev/dl/?mode=json&include=all";
const GO_DOWNLOAD: &str = "https://go.dev/dl/";
const PYTHON: &str = "https://raw.githubusercontent.com/actions/python-versions/main/versions-manifest.json";
const PYTHON_RELEASES: &str = "https://api.github.com/repos/actions/python-versions/releases/tags/";
const ADOPTIUM: &str = "https://api.adoptium.net";
const DOTNET: &str = "https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json";

const NODE_HOSTS: &[&str] = &["nodejs.org"];
const GO_HOSTS: &[&str] = &["go.dev", "dl.google.com"];
const PYTHON_HOSTS: &[&str] =
    &["raw.githubusercontent.com", "api.github.com", "github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"];
const JAVA_HOSTS: &[&str] = &["api.adoptium.net", "github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"];
const DOTNET_HOSTS: &[&str] =
    &["builds.dotnet.microsoft.com", "dotnetcli.blob.core.windows.net", "dotnetcli.azureedge.net", "download.visualstudio.microsoft.com"];

const NO_BUILD: &str = "no official build for this computer";

fn format_of(name: &str) -> String {
    if name.ends_with(".zip") { "zip" } else { "tar.gz" }.into()
}

impl Tool {
    pub(super) async fn versions_from(self, web: &Web, p: &Platform) -> Result<Vec<String>> {
        Ok(sort_desc(match self {
            Tool::Node => node_releases(web, p).await?.into_iter().map(|r| r.version).collect(),
            Tool::Go => go_builds(web, p).await?.into_keys().collect(),
            Tool::Python => python_builds(web, p).await?.into_keys().collect(),
            Tool::Java => {
                let feature = java_feature(web, "").await?;
                java_releases(web, &feature, p).await?.into_iter().map(|r| java_version(&r.version_data.semver)).collect()
            }
            Tool::Dotnet => dotnet_sdks(web, "latest", p).await?.into_keys().collect(),
        }))
    }

    pub(super) async fn resolve_from(self, web: &Web, spec: &str, p: &Platform) -> Result<Artifact> {
        match self {
            Tool::Node => resolve_node(web, spec, p).await,
            Tool::Go => {
                let mut builds = go_builds(web, p).await?;
                let version = newest(builds.keys(), spec)?.clone();
                builds.remove(&version).context(NO_BUILD)
            }
            Tool::Python => resolve_python(web, spec, p).await,
            Tool::Java => resolve_java(web, spec, p).await,
            Tool::Dotnet => resolve_dotnet(web, spec, p).await,
        }
    }
}

// --- Node.js

#[derive(Default, Deserialize)]
#[serde(default)]
struct NodeRelease {
    version: String,
    lts: Value,
    files: Vec<String>,
}

/// The name in the index's file list, in the download, and its extension.
fn node_files(p: &Platform) -> Result<(String, String, &'static str)> {
    let arch = cache_arch(&p.arch)?;
    Ok(match p.os.as_str() {
        "linux" => (format!("linux-{arch}"), format!("linux-{arch}"), "tar.gz"),
        "darwin" => (format!("osx-{arch}-tar"), format!("darwin-{arch}"), "tar.gz"),
        "windows" => (format!("win-{arch}-zip"), format!("win-{arch}"), "zip"),
        _ => bail!(NO_BUILD),
    })
}

async fn node_releases(web: &Web, p: &Platform) -> Result<Vec<NodeRelease>> {
    let mut all: Vec<NodeRelease> = get_json(web, &format!("{NODE}/index.json"), NODE_HOSTS).await?;
    let (file, _, _) = node_files(p)?;
    // A dash marks nightlies, alphas and release candidates.
    all.retain(|r| !r.version.contains('-') && r.files.contains(&file));
    for release in &mut all {
        release.version = release.version.trim_start_matches('v').into();
    }
    Ok(all)
}

async fn resolve_node(web: &Web, spec: &str, p: &Platform) -> Result<Artifact> {
    let releases = node_releases(web, p).await?;
    let lts = spec == "lts";
    let candidates = releases.iter().filter(|r| !lts || r.lts.as_str().is_some_and(|name| !name.is_empty())).map(|r| &r.version);
    let version = newest(candidates, if lts { "" } else { spec })?;
    let (_, platform, format) = node_files(p)?;
    let name = format!("node-v{version}-{platform}.{format}");
    let sums = get(web, &format!("{NODE}/v{version}/SHASUMS256.txt"), NODE_HOSTS, 1 << 20).await?;
    let sums = String::from_utf8_lossy(&sums);
    let sum = sums.lines().filter_map(|l| l.split_once(char::is_whitespace)).find(|(_, file)| file.trim() == name);
    let Some((sha256, _)) = sum else { bail!("Node.js publishes no SHA-256 for {name}") };
    Ok(Artifact {
        tool: "node".into(),
        version: version.clone(),
        arch: cache_arch(&p.arch)?.into(),
        url: format!("{NODE}/v{version}/{name}"),
        sha256: sha256.into(),
        format: format.into(),
        strip: 1,
        hosts: NODE_HOSTS,
        ..Default::default()
    })
}

// --- Go

#[derive(Default, Deserialize)]
#[serde(default)]
struct GoRelease {
    version: String,
    stable: bool,
    files: Vec<GoFile>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GoFile {
    filename: String,
    os: String,
    arch: String,
    sha256: String,
    kind: String,
    size: u64,
}

async fn go_builds(web: &Web, p: &Platform) -> Result<BTreeMap<String, Artifact>> {
    let releases: Vec<GoRelease> = get_json(web, GO_INDEX, GO_HOSTS).await?;
    let arch = cache_arch(&p.arch)?;
    let mut builds = BTreeMap::new();
    for release in releases.into_iter().filter(|r| r.stable) {
        let version = release.version.trim_start_matches("go").to_string();
        for f in release.files.into_iter().filter(|f| f.kind == "archive" && f.os == p.os && f.arch == p.arch) {
            let artifact = Artifact {
                tool: "go".into(),
                version: version.clone(),
                arch: arch.into(),
                url: format!("{GO_DOWNLOAD}{}", f.filename),
                sha256: f.sha256,
                size: f.size,
                format: format_of(&f.filename),
                strip: 1,
                hosts: GO_HOSTS,
                ..Default::default()
            };
            builds.insert(version.clone(), artifact);
        }
    }
    Ok(builds)
}

// --- Python (actions/python-versions builds)

#[derive(Default, Deserialize)]
#[serde(default)]
struct PythonRelease {
    version: String,
    stable: bool,
    files: Vec<PythonFile>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PythonFile {
    filename: String,
    arch: String,
    platform: String,
    platform_version: String,
    download_url: String,
}

async fn python_builds(web: &Web, p: &Platform) -> Result<BTreeMap<String, PythonFile>> {
    let releases: Vec<PythonRelease> = get_json(web, PYTHON, PYTHON_HOSTS).await?;
    let arch = cache_arch(&p.arch)?;
    let platform = if p.os == "windows" { "win32" } else { &p.os };
    let linux = p.os == "linux";
    if linux && p.ubuntu.is_empty() {
        bail!("the actions/python-versions builds are for Ubuntu; install Python with the distribution's packages instead");
    }
    let mut builds = BTreeMap::new();
    for release in releases.into_iter().filter(|r| r.stable) {
        let file = release.files.into_iter().find(|f| {
            f.platform == platform && f.arch == arch && (!linux || f.platform_version == p.ubuntu) && !f.filename.contains("freethreaded")
        });
        if let Some(file) = file {
            builds.insert(release.version, file);
        }
    }
    Ok(builds)
}

async fn resolve_python(web: &Web, spec: &str, p: &Platform) -> Result<Artifact> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Release {
        assets: Vec<Asset>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Asset {
        name: String,
        digest: String,
        size: u64,
    }
    let mut builds = python_builds(web, p).await?;
    let version = newest(builds.keys(), spec)?.clone();
    let file = builds.remove(&version).context(NO_BUILD)?;
    // The manifest has no digests; GitHub publishes one per release asset.
    let url = Url::parse(&file.download_url)?;
    let mut parts = url.path().rsplit('/').skip(1);
    let (Some(tag), Some("download")) = (parts.next(), parts.next()) else {
        bail!("unexpected Python download location {}", file.download_url);
    };
    let tag: String = byte_serialize(tag.as_bytes()).collect();
    let release: Release = get_json(web, &format!("{PYTHON_RELEASES}{tag}"), PYTHON_HOSTS).await?;
    let found = release.assets.iter().filter(|a| a.name == file.filename).find_map(|a| Some((a.digest.strip_prefix("sha256:")?, a.size)));
    let Some((sha256, size)) = found else { bail!("GitHub publishes no digest for {}", file.filename) };
    Ok(Artifact {
        tool: "python".into(),
        version,
        arch: file.arch,
        url: file.download_url,
        sha256: sha256.into(),
        size,
        format: format_of(&file.filename),
        hosts: PYTHON_HOSTS,
        ..Default::default()
    })
}

// --- Java (Eclipse Temurin)

#[derive(Default, Deserialize)]
#[serde(default)]
struct JavaRelease {
    binaries: Vec<JavaBinary>,
    version_data: JavaVersion,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct JavaBinary {
    package: JavaPackage,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct JavaPackage {
    name: String,
    link: String,
    checksum: String,
    size: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct JavaVersion {
    semver: String,
}

fn java_version(semver: &str) -> String {
    semver.replace('+', "-")
}

async fn java_feature(web: &Web, spec: &str) -> Result<String> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Available {
        most_recent_lts: i64,
    }
    let feature = spec.trim_start_matches('v').split('.').next().unwrap_or_default();
    if !matches!(feature, "" | "latest" | "lts") {
        return Ok(feature.into());
    }
    let info: Available = get_json(web, &format!("{ADOPTIUM}/v3/info/available_releases"), JAVA_HOSTS).await?;
    Ok(info.most_recent_lts.to_string())
}

async fn java_releases(web: &Web, feature: &str, p: &Platform) -> Result<Vec<JavaRelease>> {
    let arch = match p.arch.as_str() {
        "amd64" => "x64",
        "arm64" => "aarch64",
        _ => bail!(NO_BUILD),
    };
    let os = match p.os.as_str() {
        "darwin" => "mac",
        os @ ("linux" | "windows") => os,
        _ => bail!(NO_BUILD),
    };
    let feature: String = byte_serialize(feature.as_bytes()).collect();
    let query = format!("architecture={arch}&image_type=jdk&jvm_impl=hotspot&os={os}&vendor=eclipse&page_size=50&sort_order=DESC");
    get_json(web, &format!("{ADOPTIUM}/v3/assets/feature_releases/{feature}/ga?{query}"), JAVA_HOSTS).await
}

async fn resolve_java(web: &Web, spec: &str, p: &Platform) -> Result<Artifact> {
    let feature = java_feature(web, spec).await?;
    let releases = java_releases(web, &feature, p).await?;
    let spec = if spec == "lts" { "" } else { spec };
    let plain = |r: &JavaRelease| r.version_data.semver.split('+').next().unwrap_or_default().to_string();
    let best = releases
        .iter()
        .filter(|r| !r.binaries.is_empty() && (matches(&plain(r), spec) || java_version(&r.version_data.semver) == spec))
        .max_by(|a, b| compare(&a.version_data.semver, &b.version_data.semver));
    let Some(best) = best else { bail!("no Temurin JDK matches {spec:?}") };
    let package = &best.binaries[0].package;
    Ok(Artifact {
        tool: "java".into(),
        version: java_version(&best.version_data.semver),
        arch: cache_arch(&p.arch)?.into(),
        url: package.link.clone(),
        sha256: package.checksum.clone(),
        size: package.size,
        format: format_of(&package.name),
        strip: 1,
        hosts: JAVA_HOSTS,
        ..Default::default()
    })
}

// --- .NET SDK

#[derive(Default, Deserialize)]
#[serde(default)]
struct DotnetFile {
    rid: String,
    url: String,
    hash: String,
    name: String,
}

async fn dotnet_sdks(web: &Web, spec: &str, p: &Platform) -> Result<BTreeMap<String, DotnetFile>> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Index {
        #[serde(rename = "releases-index")]
        releases: Vec<Channel>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Channel {
        #[serde(rename = "channel-version")]
        channel: String,
        #[serde(rename = "releases.json")]
        url: String,
        #[serde(rename = "support-phase")]
        phase: String,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Releases {
        releases: Vec<Release>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Release {
        sdks: Vec<Sdk>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Sdk {
        version: String,
        files: Vec<DotnetFile>,
    }
    let index: Index = get_json(web, DOTNET, DOTNET_HOSTS).await?;
    let arch = cache_arch(&p.arch)?;
    let os = match p.os.as_str() {
        "darwin" => "osx",
        "windows" => "win",
        os => os,
    };
    let rid = format!("{os}-{arch}");
    let extension = if p.os == "windows" { ".zip" } else { ".tar.gz" };
    let newest_channel = matches!(spec, "" | "latest");
    let wanted = spec.splitn(3, '.').take(2).collect::<Vec<_>>().join(".");
    let mut sdks = BTreeMap::new();
    for channel in index.releases {
        if (!newest_channel && !matches(&channel.channel, &wanted)) || matches!(channel.phase.as_str(), "eol" | "preview") {
            continue;
        }
        let list: Releases = get_json(web, &channel.url, DOTNET_HOSTS).await?;
        // A dash marks previews.
        for sdk in list.releases.into_iter().flat_map(|r| r.sdks).filter(|s| !s.version.contains('-')) {
            if let Some(file) = sdk.files.into_iter().rfind(|f| f.rid == rid && f.name.ends_with(extension)) {
                sdks.insert(sdk.version, file);
            }
        }
        if newest_channel {
            break; // the index lists the newest channel first
        }
    }
    Ok(sdks)
}

async fn resolve_dotnet(web: &Web, spec: &str, p: &Platform) -> Result<Artifact> {
    let mut sdks = dotnet_sdks(web, spec, p).await?;
    let version = newest(sdks.keys(), spec)?.clone();
    let file = sdks.remove(&version).context(NO_BUILD)?;
    Ok(Artifact {
        tool: "dotnet".into(),
        version,
        arch: cache_arch(&p.arch)?.into(),
        format: format_of(&file.name),
        url: file.url,
        sha512: file.hash,
        hosts: DOTNET_HOSTS,
        ..Default::default()
    })
}
