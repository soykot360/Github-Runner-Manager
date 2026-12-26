//! GitHub's releases, read without an account.
use super::{REPOSITORY, REPOSITORY_URL};
use crate::web::{NO_REDIRECTS, Redirects, Web, on_hosts, read_limited};
use anyhow::{Context, Result, bail};
use aws_lc_rs::digest::{SHA256, digest};
use jiff::Timestamp;
use reqwest::header::{ACCEPT, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::fmt;
use std::time::Duration;
use url::Url;

pub const METADATA_LIMIT: u64 = 4 << 20;
pub const PACKAGE_LIMIT: u64 = 512 << 20;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Release {
    /// Read from the public web pages, which do not give exact sizes.
    #[serde(skip)]
    pub public_web: bool,
    #[serde(rename = "tag_name")]
    pub tag: String,
    pub draft: bool,
    pub immutable: bool,
    pub prerelease: bool,
    #[serde(rename = "published_at")]
    pub published: Option<Timestamp>,
    #[serde(rename = "body")]
    pub notes: String,
    pub assets: Vec<RemoteAsset>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RemoteAsset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    pub size: u64,
    pub digest: String,
}

/// GitHub answers no more API requests from this address for now.
#[derive(Debug)]
pub struct RateLimited;

impl fmt::Display for RateLimited {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GitHub release API rate limit reached")
    }
}

impl std::error::Error for RateLimited {}

pub fn client() -> Result<Web> {
    // root must not send its downloads where someone else's variables point.
    #[cfg(target_os = "linux")]
    if rustix::process::geteuid().is_root() {
        return Web::direct();
    }
    Web::new()
}

pub async fn get(web: &Web, location: &str) -> Result<Response> {
    let url = Url::parse(location)?;
    let api = url.host_str() == Some("api.github.com");
    let mut headers = HeaderMap::new();
    if api {
        headers.insert(ACCEPT, HeaderValue::from_static("application/vnd.github+json"));
        headers.insert(HeaderName::from_static("x-github-api-version"), HeaderValue::from_static("2026-03-10"));
    }
    let downloads = Redirects {
        limit: 4,
        allowed: &|u| on_hosts(u, &["release-assets.githubusercontent.com", "objects.githubusercontent.com"]),
        refusal: "unexpected update download redirect",
    };
    let redirects = if api { &NO_REDIRECTS } else { &downloads };
    let response = web.get(&url, headers, Duration::from_mins(3), redirects).await.context("update connection failed")?;
    let status = response.status();
    if status == StatusCode::OK {
        return Ok(response);
    }
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let limited = header("X-RateLimit-Remaining") == "0" || !header("Retry-After").is_empty();
    if api && (status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::FORBIDDEN && limited) {
        bail!(RateLimited);
    }
    bail!("update service returned HTTP {}", status.as_u16())
}

pub async fn metadata(web: &Web, location: &str, limit: u64) -> Result<Vec<u8>> {
    let (data, whole) = read_limited(get(web, location).await?, limit as usize).await?;
    if !whole {
        bail!("release metadata exceeds the permitted size");
    }
    Ok(data)
}

pub async fn api<T: DeserializeOwned>(web: &Web, endpoint: &str) -> Result<T> {
    let data = metadata(web, &format!("https://api.github.com/repos/{REPOSITORY}{endpoint}"), METADATA_LIMIT).await?;
    Ok(crate::json::decode(&data)?)
}

pub fn release_url(tag: &str, name: &str) -> String {
    let mut url = Url::parse(REPOSITORY_URL).expect("a valid address");
    url.path_segments_mut().expect("an address with a path").extend(["releases", "download", tag, name]);
    url.into()
}

impl Release {
    /// The one asset with this name, at the address GitHub gives it.
    pub fn asset(&self, name: &str) -> Result<&RemoteAsset> {
        let mut named = self.assets.iter().filter(|a| a.name == name);
        let Some(asset) = named.next() else {
            bail!("release asset {name} is missing");
        };
        if named.next().is_some() || asset.url != release_url(&self.tag, name) || !self.public_web && asset.size == 0 {
            bail!("release has an invalid or duplicate asset");
        }
        Ok(asset)
    }

    pub async fn metadata(&self, web: &Web, name: &str) -> Result<Vec<u8>> {
        let asset = self.asset(name)?;
        if self.public_web {
            let data = metadata(web, &asset.url, METADATA_LIMIT).await?;
            if asset.digest != format!("sha256:{}", crate::hex(digest(&SHA256, &data).as_ref())) {
                bail!("public release metadata does not match its advertised digest");
            }
            return Ok(data);
        }
        if asset.size > METADATA_LIMIT {
            bail!("release metadata exceeds the permitted size");
        }
        let data = metadata(web, &asset.url, asset.size).await?;
        if data.len() as u64 != asset.size {
            bail!("release metadata length mismatch");
        }
        Ok(data)
    }
}
