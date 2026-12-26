use super::{Client, StatusCode, User, required_permission, runner_endpoint};
use crate::json;
use anyhow::{Result, bail};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use regex::Regex;
use reqwest::Method;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::LazyLock;

/// GitHub's refusal of a request, without any text from the response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessError {
    pub http: u16,
    pub status: &'static str,
}

impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GitHub API HTTP {}", self.http)?;
        let hint = match self.status {
            "invalid_credential" => "credential is invalid, expired or revoked",
            "sso_required" => "authorize the credential for the organization's SAML SSO",
            "rate_limited" => "rate limited; wait before retrying",
            "organization_approval_required" => "the organization must approve this token",
            "missing_or_hidden" => "resource is missing or hidden from this credential",
            "missing_permission" => "permission, membership or organization policy prevents access",
            _ => return Ok(()),
        };
        write!(f, ": {hint}")
    }
}

impl std::error::Error for AccessError {}

impl AccessError {
    pub(super) fn new(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> AccessError {
        AccessError { http: status.as_u16(), status: access_status(status, headers, body) }
    }
}

pub(super) fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

pub(super) fn access_status(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> &'static str {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Response {
        message: String,
    }
    let message = json::decode::<Response>(body).unwrap_or_default().message.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| message.contains(w));
    match status {
        StatusCode::UNAUTHORIZED => "invalid_credential",
        StatusCode::TOO_MANY_REQUESTS => "rate_limited",
        StatusCode::NOT_FOUND => "missing_or_hidden",
        StatusCode::FORBIDDEN => {
            if header(headers, "X-RateLimit-Remaining") == "0" || !header(headers, "Retry-After").is_empty() || says(&["rate limit"]) {
                "rate_limited"
            } else if header(headers, "X-GitHub-SSO").contains("required") {
                "sso_required"
            } else if says(&["approval"]) && says(&["pending", "awaiting", "requires"]) {
                "organization_approval_required"
            } else {
                "missing_permission"
            }
        }
        _ => "unverified",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capability {
    pub feature: String,
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub required: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

fn unverified(feature: &str, detail: &str) -> Capability {
    Capability { feature: feature.into(), status: "unverified".into(), detail: detail.into(), ..Default::default() }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessReport {
    pub user: User,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub expires_at: String,
    pub capabilities: Vec<Capability>,
}

/// GitHub has used all three of these forms for the token expiry header.
fn token_expiry(value: &str) -> Option<Timestamp> {
    if let Ok(time) = value.parse::<Timestamp>() {
        return Some(time);
    }
    let (civil, zone) = value.rsplit_once(' ')?;
    if zone.is_empty() || !zone.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    ["%Y-%m-%d %H:%M:%S", "%a, %d %b %Y %H:%M:%S"]
        .iter()
        .find_map(|layout| DateTime::strptime(layout, civil).ok())
        .and_then(|t| TimeZone::UTC.to_timestamp(t).ok())
}

impl Client {
    async fn probe(&self, feature: &str, endpoint: &str) -> Capability {
        static PERMISSIONS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_,;= -]{1,256}$").unwrap());
        let (headers, result) = self.exchange(Method::GET, endpoint, StatusCode::OK, None).await;
        let mut found = Capability { feature: feature.into(), status: "available".into(), ..Default::default() };
        if let Err(e) = result {
            (found.status, found.detail) = match e.downcast_ref::<AccessError>() {
                Some(denied) => (denied.status.into(), denied.to_string()),
                None => (
                    "unverified".into(),
                    "GitHub could not be reached or returned an unreadable response. Check your connection before retrying".into(),
                ),
            };
        }
        let hint = header(&headers, "X-Accepted-GitHub-Permissions");
        if PERMISSIONS.is_match(hint) {
            found.required = hint.into();
        }
        found
    }

    /// Reports what the credential can read. It never changes anything.
    pub async fn validate_access(&self, scope: &str, owner: &str, repository: &str) -> Result<AccessReport> {
        let prefix = if scope == "identity" {
            String::new()
        } else {
            let target = if scope == "repo" { format!("{owner}/{repository}") } else { owner.into() };
            let endpoint = runner_endpoint(scope, &target)?;
            endpoint.strip_suffix("/actions/runners").unwrap_or(&endpoint).to_string()
        };
        let identity = if self.installation.is_some() { "/installation/repositories?per_page=1" } else { "/user" };
        let (headers, body) = self.exchange(Method::GET, identity, StatusCode::OK, None).await;
        let body = body?;
        let user = match &self.installation {
            Some(i) => User { login: i.account.login.clone(), id: i.id },
            None => match json::decode::<User>(&body) {
                Ok(user) if user.id > 0 && !user.login.is_empty() => user,
                _ => bail!("GitHub returned an invalid account identity"),
            },
        };
        let expires = token_expiry(header(&headers, "GitHub-Authentication-Token-Expiration"));
        let mut found = vec![Capability { feature: "GitHub identity".into(), status: "available".into(), ..Default::default() }];
        if scope == "identity" {
            if self.installation.is_some() {
                found.push(self.probe("View repositories", "/installation/repositories?per_page=1").await);
            } else {
                found.push(self.probe("View repositories", "/user/repos?per_page=1").await);
                found.push(self.probe("View organizations", "/user/orgs?per_page=1").await);
            }
            let choose = "Check access to a specific repository or organization";
            found.push(unverified("View runners and groups", choose));
            found.push(unverified("Register or remove runners, change labels or groups", choose));
            found.push(unverified("Runner job activity", "Check access to a specific repository"));
        } else {
            found.push(self.probe("Resource visibility", &prefix).await);
            found.push(self.probe("Runner inventory", &format!("{prefix}/actions/runners?per_page=1")).await);
            found.push(unverified("Write access", "Read-only probes cannot prove permission to mutate resources"));
            if scope != "repo" {
                found.push(self.probe("Runner group inventory", &format!("{prefix}/actions/runner-groups?per_page=1")).await);
            }
            found.push(Capability {
                required: required_permission(scope).into(),
                ..unverified(
                    "Register, remove and relabel runners",
                    "Read-only probes cannot prove write access. GitHub checks it when a token is requested",
                )
            });
        }
        Ok(AccessReport {
            user,
            expires_at: expires.map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default(),
            capabilities: found,
        })
    }
}
