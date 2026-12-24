//! Reads from publishers' web sites. Redirects are followed only to hosts the
//! caller allows, and no request carries a credential.
use anyhow::{Result, anyhow, bail};
use aws_lc_rs::digest::{Algorithm, Context};
use reqwest::header::{HeaderMap, LOCATION, USER_AGENT};
use reqwest::{Response, redirect};
use std::fmt;
use std::io::Write;
use std::time::Duration;
use tempfile::NamedTempFile;
use url::Url;

/// A redirect led somewhere the caller does not allow.
#[derive(Debug)]
pub struct Offsite(pub &'static str);

impl fmt::Display for Offsite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Offsite {}

#[derive(Clone)]
pub struct Web {
    http: reqwest::Client,
    /// Tests send every request to this server, which reads the real address
    /// from the x-url header.
    #[cfg(test)]
    server: Option<String>,
}

/// How far redirects may lead.
pub struct Redirects<'a> {
    pub limit: usize,
    pub allowed: &'a (dyn Fn(&Url) -> bool + Sync),
    pub refusal: &'static str,
}

pub const NO_REDIRECTS: Redirects<'static> = Redirects { limit: 0, allowed: &|_| false, refusal: "" };

impl Web {
    pub fn new() -> Result<Web> {
        Ok(Web {
            http: reqwest::Client::builder().redirect(redirect::Policy::none()).build()?,
            #[cfg(test)]
            server: None,
        })
    }

    #[cfg(test)]
    pub fn to(server: &crate::testserver::Server) -> Web {
        Web { server: Some(server.url.clone()), ..Web::new().unwrap() }
    }

    /// timeout covers each request with its body.
    pub async fn get(&self, url: &Url, headers: HeaderMap, timeout: Duration, redirects: &Redirects<'_>) -> Result<Response> {
        let mut url = url.clone();
        for hop in 0.. {
            let target = url.clone();
            #[cfg(test)]
            let target = self.server.as_ref().map_or(target, |s| Url::parse(s).unwrap());
            let request = self.http.get(target).headers(headers.clone()).header(USER_AGENT, "GitHub-Runner-Manager").timeout(timeout);
            #[cfg(test)]
            let request = request.header("x-url", url.as_str());
            let response = tokio::time::timeout(Duration::from_secs(30), request.send())
                .await
                .map_err(|_| anyhow!("timeout awaiting response headers"))?
                .map_err(reqwest::Error::without_url)?;
            let next = response.headers().get(LOCATION).and_then(|l| l.to_str().ok()).map(|l| url.join(l));
            match next {
                Some(next) if redirects.limit > 0 && response.status().is_redirection() => {
                    let next = next.map_err(|_| Offsite(redirects.refusal))?;
                    if hop >= redirects.limit || !(redirects.allowed)(&next) {
                        return Err(Offsite(redirects.refusal).into());
                    }
                    url = next;
                }
                _ => return Ok(response),
            }
        }
        unreachable!("the redirect limit ends the loop")
    }
}

/// HTTPS on one of hosts, without a user name in the address.
pub fn on_hosts(url: &Url, hosts: &[&str]) -> bool {
    url.scheme() == "https" && url.port().is_none() && url.username().is_empty() && url.password().is_none() && url.host_str().is_some_and(|h| hosts.contains(&h))
}

/// Reads up to limit bytes and reports whether that was the whole body.
pub async fn read_limited(mut response: Response, limit: usize) -> Result<(Vec<u8>, bool)> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
        if body.len() + chunk.len() > limit {
            body.extend_from_slice(&chunk[..limit - body.len()]);
            return Ok((body, false));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, true))
}

/// Writes a body of at most limit bytes to file and returns its size and digest.
pub async fn save(mut response: Response, file: &mut NamedTempFile, limit: u64, algorithm: &'static Algorithm) -> Result<(u64, Vec<u8>)> {
    let mut digest = Context::new(algorithm);
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
        size += chunk.len() as u64;
        if size > limit {
            bail!(TooLong);
        }
        digest.update(&chunk);
        file.write_all(&chunk)?;
    }
    file.flush()?;
    Ok((size, digest.finish().as_ref().to_vec()))
}

/// The body was longer than the publisher said.
#[derive(Debug)]
pub struct TooLong;

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the download is longer than expected")
    }
}

impl std::error::Error for TooLong {}
