//! Checks and verifies standalone releases without GitHub credentials.
mod host;
mod install;
mod public_web;
mod relaunch;
mod release;
mod settings;
mod signatures;
#[cfg(test)]
mod tests;

pub use host::{ubuntu_package, windows_package};
pub use install::{install, run_system_update};
pub use relaunch::{relaunch, wait_for_replaced};
pub use settings::{Preferences, alerts_muted, mute_alerts, preferences, set_preferences, set_watched, watched};

use crate::web::{self, TooLong, Web};
use anyhow::{Context as _, Result, anyhow, bail};
use aws_lc_rs::digest::{Context, SHA256};
use host::Host;
use jiff::Timestamp;
use regex::Regex;
use release::{PACKAGE_LIMIT, RateLimited, Release, api, client, get, release_url};
use semver::Version;
use serde::{Deserialize, Serialize};
use settings::Store;
use std::cmp::Ordering;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

const REPOSITORY: &str = "soykot360/Github-Runner-Manager";
const REPOSITORY_URL: &str = "https://github.com/soykot360/Github-Runner-Manager";
const SOURCE_REF: &str = "refs/heads/production";
const CHECK_LIMIT: Duration = Duration::from_mins(2);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    pub name: String,
    pub platform: String,
    pub size: u64,
    pub sha256: String,
}

/// What a check found, and later where the verified package is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    pub current: String,
    pub channel: String,
    pub status: String,
    #[serde(with = "time")]
    pub checked: Option<Timestamp>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(rename = "source_commit", skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(with = "time")]
    pub published: Option<Timestamp>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub release_url: String,
    #[serde(rename = "native_signing", skip_serializing_if = "String::is_empty")]
    pub signing: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(rename = "artifact_verified")]
    pub verified: bool,
}

/// JSON output spells a time that is not known as the first day of year 1.
mod time {
    use jiff::Timestamp;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    const UNKNOWN: &str = "0001-01-01T00:00:00Z";

    pub fn serialize<S: Serializer>(time: &Option<Timestamp>, out: S) -> Result<S::Ok, S::Error> {
        match time {
            Some(time) => time.serialize(out),
            None => out.serialize_str(UNKNOWN),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Timestamp>, D::Error> {
        let text = String::deserialize(from)?;
        if text == UNKNOWN {
            return Ok(None);
        }
        text.parse().map(Some).map_err(serde::de::Error::custom)
    }
}

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).unwrap());
    };
}
pattern!(TAG, r"^v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:alpha|beta|rc)\.[1-9][0-9]*)?$");
pattern!(DIGEST, r"^[0-9a-f]{64}$");
pattern!(COMMIT, r"^[0-9a-f]{40}$");

fn parse(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v')?).ok()
}

/// Orders tags; one that names no version comes before every version.
fn compare(a: &str, b: &str) -> Ordering {
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a.cmp_precedence(&b),
        (a, b) => a.is_some().cmp(&b.is_some()),
    }
}

fn is_prerelease(tag: &str) -> bool {
    parse(tag).is_some_and(|v| !v.pre.is_empty())
}

/// The releases newer than current that channel may offer, newest first.
fn eligible(releases: &[Release], current: &str, channel: &str) -> Vec<Release> {
    let offered = |r: &&Release| {
        let prerelease = is_prerelease(&r.tag);
        !r.draft && r.immutable && TAG.is_match(&r.tag) && prerelease == r.prerelease && !(prerelease && channel == "stable") && compare(&r.tag, current).is_gt()
    };
    let mut selected: Vec<_> = releases.iter().filter(offered).cloned().collect();
    selected.sort_by(|a, b| compare(&b.tag, &a.tag));
    selected
}

async fn within<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(limit, work).await.map_err(|_| anyhow!("the update service did not answer in time"))?
}

fn known_channel(channel: &str) -> Result<()> {
    if !matches!(channel, "stable" | "beta") {
        bail!("update channel must be stable or beta");
    }
    Ok(())
}

/// Reads the public releases and authenticates the metadata and build digest
/// of the newest one for this computer.
pub async fn check(current: &str, channel: &str, product: &str) -> Result<Update> {
    within(CHECK_LIMIT, async {
        let web = client()?;
        match check_with(&web, current, channel, product, false).await {
            Err(e) if e.is::<RateLimited>() => check_with(&web, current, channel, product, true)
                .await
                .context("GitHub limited API requests and the public release could not be verified"),
            result => result,
        }
    })
    .await
}

async fn check_with(web: &Web, current: &str, channel: &str, product: &str, public_web: bool) -> Result<Update> {
    let mut result = Update { current: current.into(), channel: channel.into(), status: "up_to_date".into(), ..Update::default() };
    known_channel(channel)?;
    let product = install::installed_product(product);
    let running = format!("v{current}");
    if parse(&running).is_none() {
        bail!("a versioned application build is required for update checks");
    }
    let host = Host::current();
    if host.package(product, "test").is_none() || !host.supported().await {
        result.status = "unsupported_platform".into();
        result.checked = Some(Timestamp::now());
        return Ok(result);
    }
    let mut truncated = false;
    let items = if public_web {
        let mut releases = public_web::index(web).await?;
        truncated = releases.len() >= 10;
        releases.retain(|r| compare(&r.tag, &running).is_gt() && (channel == "beta" || !r.prerelease));
        releases.sort_by(|a, b| compare(&b.tag, &a.tag));
        releases
    } else {
        let mut releases = Vec::new();
        for page in 1.. {
            let next: Vec<Release> = api(web, &format!("/releases?per_page=30&page={page}")).await?;
            let last = next.len() < 30;
            releases.extend(next);
            if last {
                break;
            }
            if page == 10 {
                bail!("release feed exceeded the supported page limit");
            }
        }
        eligible(&releases, &running, channel)
    };
    let found_newer = !items.is_empty();
    for mut item in items {
        if public_web {
            item = public_web::load(web, item).await?;
        }
        let version = &item.tag[1..];
        let Some(name) = host.package(product, version).filter(|n| item.assets.iter().any(|a| a.name == *n)) else {
            continue;
        };
        let (asset, commit) = signatures::authenticate(web, &item, &name, &host.key()).await?;
        Store::open()?.remember(channel, &item.tag, &commit).await?;
        return Ok(Update {
            status: "available".into(),
            artifact: Some(asset),
            source: commit,
            version: version.into(),
            published: item.published,
            notes: item.notes.chars().take(6000).collect(),
            release_url: format!("{REPOSITORY_URL}/releases/tag/{}", item.tag),
            signing: match host.os {
                "darwin" => "Ad-hoc signing; Apple notarization unavailable",
                "windows" => "Trusted Authenticode signing unavailable",
                _ => "Release attestation and signed manifest",
            }
            .into(),
            checked: Some(Timestamp::now()),
            ..result
        });
    }
    if truncated {
        bail!("the public feed only lists recent releases. Try again after the GitHub API limit resets");
    }
    Store::open()?.check_replay(channel, &running).await?;
    if found_newer {
        result.status = "no_compatible_package".into();
    }
    result.checked = Some(Timestamp::now());
    Ok(result)
}

/// Authenticates the release named in the package even if a newer release
/// exists. It does not offer that release as an update.
pub async fn verify_package(current: &str, channel: &str, product: &str, path: &Path) -> Result<Update> {
    known_channel(channel)?;
    let host = Host::current();
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    // An update the app itself offers may be the package for a shared folder.
    let tag = host.tag_of(name, product).or_else(|| host.tag_of(name, install::installed_product(product)));
    let Some(tag) = tag.filter(|t| channel == "beta" || !is_prerelease(t)) else {
        bail!("select a package for this system, product and release channel");
    };
    let result = within(CHECK_LIMIT, published_package(&tag, channel, name, &host.key())).await?;
    verify_file(Update { current: current.into(), ..result }, path)
}

/// Authenticates one package of the release with this tag.
async fn published_package(tag: &str, channel: &str, name: &str, platform: &str) -> Result<Update> {
    let web = client()?;
    let mut item = match api(&web, &format!("/releases/tags/{tag}")).await {
        Err(e) if e.is::<RateLimited>() => public_web::load(&web, Release { tag: tag.into(), ..Release::default() }).await?,
        item => item?,
    };
    if item.tag != tag || eligible(std::slice::from_ref(&item), "", channel).len() != 1 {
        bail!("package must belong to a published, immutable release");
    }
    let (asset, commit) = match signatures::authenticate(&web, &item, name, platform).await {
        Err(e) if e.is::<RateLimited>() && !item.public_web => {
            item = public_web::load(&web, Release { tag: tag.into(), published: item.published, ..Release::default() }).await?;
            signatures::authenticate(&web, &item, name, platform).await?
        }
        proven => proven?,
    };
    Ok(Update {
        channel: channel.into(),
        status: "verified".into(),
        checked: Some(Timestamp::now()),
        version: tag[1..].into(),
        source: commit,
        published: item.published,
        artifact: Some(asset),
        release_url: format!("{REPOSITORY_URL}/releases/tag/{tag}"),
        ..Update::default()
    })
}

/// Saves the verified package of this exact version for another computer,
/// which runs the given Ubuntu release, into folder.
pub async fn download_for_ubuntu(version: &str, product: &str, ubuntu: &str, arch: &str, folder: &Path) -> Result<Update> {
    let package = ubuntu_package(version, product, ubuntu, arch).with_context(|| format!("there is no package for Ubuntu {ubuntu} on {arch}"))?;
    download_exactly(version, package, folder).await
}

/// The same for a computer with Windows.
pub async fn download_for_windows(version: &str, arch: &str, folder: &Path) -> Result<Update> {
    download_exactly(version, windows_package(version, arch).with_context(|| format!("there is no package for Windows on {arch}"))?, folder).await
}

async fn download_exactly(version: &str, (name, platform): (String, String), folder: &Path) -> Result<Update> {
    let tag = format!("v{version}");
    if !TAG.is_match(&tag) {
        bail!("only a released version of this app can be installed on another computer");
    }
    let result = within(CHECK_LIMIT, published_package(&tag, "beta", &name, &platform)).await?;
    download(result, folder).await
}

const CHANGED: &str = "package size or SHA-256 verification failed";

fn checkable(asset: &Artifact) -> Result<()> {
    if asset.size == 0 || asset.size > PACKAGE_LIMIT || !DIGEST.is_match(&asset.sha256) {
        bail!("invalid signed package size or checksum");
    }
    Ok(())
}

/// Saves the package the check authenticated in folder.
pub async fn download(result: Update, folder: &Path) -> Result<Update> {
    let asset = result.artifact.as_ref().filter(|a| TAG.is_match(&format!("v{}", result.version)) && Path::new(&a.name).file_name() == Some(a.name.as_ref()));
    let asset = asset.context("no authenticated compatible update")?;
    checkable(asset)?;
    let mut file = tempfile::Builder::new().prefix(".ghrunner-download-").tempfile_in(folder)?;
    let response = get(&client()?, &release_url(&format!("v{}", result.version), &asset.name)).await?;
    let (size, digest) = web::save(response, &mut file, asset.size, &SHA256).await.map_err(|e| if e.is::<TooLong>() { anyhow!(CHANGED) } else { e })?;
    if size != asset.size || crate::hex(&digest) != asset.sha256 {
        bail!(CHANGED);
    }
    let path = folder.join(&asset.name);
    file.persist_noclobber(&path).map_err(|e| e.error).context("save verified update without overwriting")?;
    Ok(Update { path: text(&path), verified: true, ..result })
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Checks a file the person selected against the authenticated package.
pub fn verify_file(result: Update, path: &Path) -> Result<Update> {
    let Some(asset) = result.artifact.as_ref().filter(|a| path.file_name() == Some(a.name.as_ref())) else {
        bail!("select the authenticated package for this system");
    };
    if !fs_err::symlink_metadata(path)?.is_file() {
        bail!("update package must be a regular file");
    }
    let file = open_no_link(path)?;
    if !file.metadata()?.is_file() {
        bail!("update package changed while opening it");
    }
    verify_payload(file, asset)?;
    Ok(Update { path: text(path), verified: true, ..result })
}

/// Opens path itself, never what a link put in its place points to.
fn open_no_link(path: &Path) -> Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    options.open(path).with_context(|| path.display().to_string())
}

fn verify_payload(reader: impl Read, asset: &Artifact) -> Result<()> {
    checkable(asset)?;
    let mut reader = reader.take(asset.size + 1);
    let mut digest = Context::new(&SHA256);
    let mut buffer = vec![0; 1 << 16];
    let mut size = 0;
    loop {
        match reader.read(&mut buffer)? {
            0 => break,
            n => {
                size += n as u64;
                digest.update(&buffer[..n]);
            }
        }
    }
    if size != asset.size || crate::hex(digest.finish().as_ref()) != asset.sha256 {
        bail!(CHANGED);
    }
    Ok(())
}

fn executable() -> Result<PathBuf> {
    let program = crate::platform::program()?.into_os_string().into_string().map_err(|_| anyhow!("the path of this program is not valid text"))?;
    Ok(crate::runners::resolve(&program)?.into())
}
