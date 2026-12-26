//! GitHub Cloud account and runner operations.
mod access;
mod app;
mod manage;
mod runners;
mod workflows;

pub use access::{AccessError, AccessReport, Capability};
pub use app::{App, AppInfo, AppKey, Installation};
pub use manage::{Job, JitConfig, required_permission};
pub use runners::{Runner, RunnerGroup, RunnerLabel, RunnerToken};
pub use workflows::WorkflowRun;

use crate::json;
use crate::web::read_limited;
use anyhow::{Result, anyhow, bail};
use app::InstallationToken;
use regex::Regex;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, USER_AGENT};
use reqwest::{Method, Response, StatusCode, redirect};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const MAX_RESPONSE: usize = 16 << 20;
const API: &str = "https://api.github.com";

#[derive(Clone)]
enum Credential {
    Token(String),
    Installation(Arc<InstallationToken>),
}

#[derive(Clone)]
pub struct Client {
    base: String,
    credential: Credential,
    installation: Option<Installation>,
    http: reqwest::Client,
    retry_delay: Duration,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    pub login: String,
    pub id: i64,
}

/// Explains why a host saved by an older version is not contacted.
pub fn removed_host(host: &str) -> anyhow::Error {
    anyhow!(
        "{host} is a GitHub Enterprise host; GitHub Runner Manager now manages github.com only and never contacts that host (see docs/migration.md)"
    )
}

/// Reports whether host is a well-formed GitHub Enterprise hostname that older
/// versions saved. It only recognises such data; nothing contacts it.
pub fn legacy_host(host: &str) -> bool {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+$").unwrap());
    host != "github.com" && NAME.is_match(host)
}

fn valid_token(token: &str) -> bool {
    (1..=2560).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
}

fn valid_name(name: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$").unwrap());
    NAME.is_match(name) && name != "." && name != ".."
}

fn valid_repository(name: &str) -> bool {
    name.split_once('/').is_some_and(|(owner, repo)| valid_name(owner) && valid_name(repo))
}

pub fn runner_endpoint(scope: &str, target: &str) -> Result<String> {
    match scope {
        "repo" if valid_repository(target) => Ok(format!("/repos/{target}/actions/runners")),
        "org" if valid_name(target) => Ok(format!("/orgs/{target}/actions/runners")),
        _ => bail!("invalid runner scope or target"),
    }
}

impl Client {
    /// A client for the github.com API.
    pub fn new(token: &str) -> Result<Client> {
        if !valid_token(token) {
            bail!("a valid GitHub token or saved account is required");
        }
        Client::with(Credential::Token(token.into()), None)
    }

    fn with(credential: Credential, installation: Option<Installation>) -> Result<Client> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).redirect(redirect::Policy::none()).build()?;
        Ok(Client { base: API.into(), credential, installation, http, retry_delay: Duration::from_secs(2) })
    }

    /// host must be github.com: saved data from versions that managed GitHub
    /// Enterprise names its host, and such a host is refused here rather than
    /// contacted or sent to github.com.
    pub fn new_for_host(token: &str, host: &str) -> Result<Client> {
        if !host.is_empty() && host != "github.com" {
            return Err(removed_host(host));
        }
        Client::new(token)
    }

    pub async fn get<T: DeserializeOwned>(&self, endpoint: &str) -> Result<T> {
        self.send(Method::GET, endpoint, StatusCode::OK, None).await
    }

    async fn send<T: DeserializeOwned>(&self, method: Method, endpoint: &str, expected: StatusCode, payload: Option<Value>) -> Result<T> {
        json::decode(&self.exchange(method, endpoint, expected, payload).await.1?).map_err(|_| anyhow!("invalid GitHub response"))
    }

    /// Sends a request whose answer has no content that matters.
    async fn call(&self, method: Method, endpoint: &str, expected: StatusCode) -> Result<()> {
        self.exchange(method, endpoint, expected, None).await.1.map(drop)
    }

    /// Returns the response headers too, also when GitHub refused the request.
    async fn exchange(&self, method: Method, endpoint: &str, expected: StatusCode, payload: Option<Value>) -> (HeaderMap, Result<Vec<u8>>) {
        let response = match self.request(method, endpoint, payload).await {
            Ok(response) => response,
            Err(e) => return (HeaderMap::new(), Err(e)),
        };
        let headers = response.headers().clone();
        let status = response.status();
        let body = if status == expected {
            read_limited(response, MAX_RESPONSE).await.and_then(|(body, whole)| {
                if whole { Ok(body) } else { Err(anyhow!("GitHub response exceeds size limit")) }
            })
        } else {
            let message = read_limited(response, 8192).await.map(|(body, _)| body).unwrap_or_default();
            Err(AccessError::new(status, &headers, &message).into())
        };
        (headers, body)
    }

    async fn request(&self, method: Method, endpoint: &str, payload: Option<Value>) -> Result<Response> {
        if !endpoint.starts_with('/') || endpoint.starts_with("//") || endpoint.bytes().any(|b| b.is_ascii_control() || b == b' ') {
            bail!("invalid GitHub API endpoint");
        }
        let token = self.bearer_token().await?;
        let mut request = self
            .http
            .request(method, format!("{}{endpoint}", self.base))
            .header(AUTHORIZATION, format!("Bearer {token}"))
            .header(ACCEPT, "application/vnd.github+json")
            .header(USER_AGENT, "GitHub-Runner-Manager");
        if self.base == API {
            request = request.header("X-GitHub-Api-Version", "2026-03-10");
        }
        if let Some(payload) = payload {
            request = request.header(CONTENT_TYPE, "application/json").body(payload.to_string());
        }
        request.send().await.map_err(|e| anyhow::Error::new(e.without_url()).context("GitHub connection failed"))
    }

    /// Who the client acts as. An App installation has no user, so it reports
    /// the installation's account after proving its token works.
    pub async fn self_user(&self) -> Result<User> {
        match &self.installation {
            Some(i) => {
                self.call(Method::GET, "/installation/repositories?per_page=1", StatusCode::OK).await?;
                Ok(User { login: i.account.login.clone(), id: i.id })
            }
            None => self.get("/user").await,
        }
    }

    /// What the credential can see: the user's repositories, or those the App
    /// installation was granted.
    pub async fn repositories(&self) -> Result<Vec<Value>> {
        match self.installation {
            Some(_) => self.list_in("/installation/repositories", "repositories").await,
            None => self.list_in("/user/repos", "").await,
        }
    }

    /// The user's organizations, or the installation's organization when the
    /// App is installed on one.
    pub async fn organizations(&self) -> Result<Vec<Value>> {
        match &self.installation {
            Some(i) if i.target == "Organization" => Ok(vec![serde_json::to_value(&i.account)?]),
            Some(_) => Ok(vec![]),
            None => self.list_in("/user/orgs", "").await,
        }
    }

    /// The App installation the client acts for, if any.
    pub fn installation(&self) -> Option<&Installation> {
        self.installation.as_ref()
    }

    pub async fn list(&self, endpoint: &str, runners: bool) -> Result<Vec<Value>> {
        self.list_in(endpoint, if runners { "runners" } else { "" }).await
    }

    async fn list_in(&self, endpoint: &str, collection: &str) -> Result<Vec<Value>> {
        let mut all = Vec::new();
        for page in 1..=100 {
            let path = format!("{endpoint}?per_page=100&page={page}");
            let body = self.exchange(Method::GET, &path, StatusCode::OK, None).await.1?;
            let mut value: Value = serde_json::from_slice(&body).map_err(|_| anyhow!("invalid GitHub response"))?;
            if !collection.is_empty() {
                let Some(items) = value.as_object_mut().and_then(|o| o.get_mut(collection)) else {
                    bail!("invalid GitHub API collection response");
                };
                value = items.take();
            }
            let items = match value {
                Value::Array(items) => items,
                Value::Null => vec![],
                _ if collection.is_empty() => bail!("invalid GitHub response"),
                _ => bail!("invalid GitHub API collection response"),
            };
            let count = items.len();
            all.extend(items);
            if count < 100 {
                return Ok(all);
            }
        }
        bail!("pagination safety limit reached")
    }

    /// The token requests use now, fetching a fresh App installation token when
    /// needed. Callers must keep it out of logs and state.
    pub async fn bearer_token(&self) -> Result<String> {
        match &self.credential {
            Credential::Token(token) => Ok(token.clone()),
            Credential::Installation(source) => source.get().await,
        }
    }
}

#[cfg(test)]
mod tests;
