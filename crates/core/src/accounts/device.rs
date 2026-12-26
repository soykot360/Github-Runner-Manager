use crate::web::read_limited;
use anyhow::{Result, anyhow, bail};
use jiff::{SignedDuration, Timestamp};
use regex::Regex;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::{StatusCode, redirect};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use std::time::Duration;
use url::form_urlencoded::Serializer;
use uuid::Uuid;
use zeroize::Zeroizing;

const PAGE: &str = "https://github.com/login/device";
const EXPIRED: &str = "GitHub authorization expired. Start again for a new device code";
pub(super) const INVALID: &str = "GitHub returned an invalid device authorization response";

#[derive(Clone, Debug, Serialize)]
pub struct DevicePrompt {
    pub id: String,
    pub user_code: String,
    pub expires_at: Timestamp,
}

pub struct DeviceSession {
    pub prompt: DevicePrompt,
    config: DeviceConfig,
    code: Zeroizing<String>,
    interval: Duration,
}

#[derive(Clone)]
pub(super) struct DeviceConfig {
    client_id: String,
    base: String,
    http: reqwest::Client,
}

/// A build can set the public identifier of a registered project OAuth App;
/// local deployments can provide their own.
fn client_id() -> Option<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_]{10,80}$").unwrap());
    let set = std::env::var("GHRUNNER_OAUTH_CLIENT_ID").ok().filter(|v| !v.is_empty());
    set.or_else(|| option_env!("GHRUNNER_PUBLIC_OAUTH_CLIENT_ID").map(Into::into)).filter(|id| ID.is_match(id))
}

pub fn device_configured() -> bool {
    client_id().is_some()
}

pub async fn start_device(private_repos: bool) -> Result<DeviceSession> {
    let Some(id) = client_id() else {
        bail!("browser authorization requires a project OAuth App with device flow enabled");
    };
    DeviceConfig::new(&id, "https://github.com")?.start(private_repos).await
}

impl DeviceConfig {
    pub(super) fn new(client_id: &str, base: &str) -> Result<DeviceConfig> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).redirect(redirect::Policy::none()).build()?;
        Ok(DeviceConfig { client_id: client_id.into(), base: base.into(), http })
    }

    pub(super) async fn start(self, private_repos: bool) -> Result<DeviceSession> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Reply {
            device_code: String,
            user_code: String,
            verification_uri: String,
            interval: u64,
            expires_in: u64,
        }
        static USER_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9]{4}-[A-Z0-9]{4}$").unwrap());
        let scope = if private_repos { "read:org repo" } else { "read:org" };
        let reply: Reply = self.post("/login/device/code", &[("client_id", &self.client_id), ("scope", scope)]).await?;
        if reply.verification_uri != PAGE
            || !USER_CODE.is_match(&reply.user_code)
            || !(1..=512).contains(&reply.device_code.len())
            || !(1..=60).contains(&reply.interval)
            || !(reply.interval..=1800).contains(&reply.expires_in)
        {
            bail!(INVALID);
        }
        Ok(DeviceSession {
            prompt: DevicePrompt {
                id: Uuid::new_v4().to_string(),
                user_code: reply.user_code,
                expires_at: Timestamp::now() + SignedDuration::from_secs(reply.expires_in as i64),
            },
            config: self,
            code: Zeroizing::new(reply.device_code),
            interval: Duration::from_secs(reply.interval),
        })
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T> {
        const LIMIT: usize = 32 << 10;
        let body = Serializer::new(String::new()).extend_pairs(fields).finish();
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ACCEPT, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| anyhow!("could not reach GitHub authorization. Check your network and retry"))?;
        if response.status() != StatusCode::OK {
            bail!("GitHub could not start or continue browser authorization. Check the device-flow settings and retry");
        }
        match read_limited(response, LIMIT).await {
            Ok((body, true)) => crate::json::decode(&Zeroizing::new(body)).map_err(|_| anyhow!(INVALID)),
            _ => bail!(INVALID),
        }
    }
}

impl DeviceSession {
    /// Waits until the person approves the code and returns the new token.
    pub async fn wait(&self) -> Result<String> {
        let left = Duration::try_from(self.prompt.expires_at.duration_since(Timestamp::now())).unwrap_or_default();
        // The code can also expire in the middle of a request.
        tokio::time::timeout(left, self.poll()).await.unwrap_or_else(|_| Err(anyhow!(EXPIRED)))
    }

    async fn poll(&self) -> Result<String> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Reply {
            access_token: String,
            token_type: String,
            error: String,
            interval: u64,
        }
        let fields =
            [("client_id", self.config.client_id.as_str()), ("device_code", &self.code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")];
        let mut delay = self.interval;
        loop {
            tokio::time::sleep(delay).await;
            let reply: Reply = self.config.post("/login/oauth/access_token", &fields).await?;
            match reply.error.as_str() {
                "" if (1..=2560).contains(&reply.access_token.len()) && reply.token_type.eq_ignore_ascii_case("bearer") => return Ok(reply.access_token),
                "" => bail!(INVALID),
                "authorization_pending" => {}
                "slow_down" if reply.interval > 1800 => bail!(INVALID),
                "slow_down" => delay = (delay + Duration::from_secs(5)).max(Duration::from_secs(reply.interval)),
                "access_denied" => bail!("authorization was declined on GitHub"),
                "expired_token" | "token_expired" => bail!(EXPIRED),
                _ => bail!("GitHub rejected device authorization. Check the OAuth App configuration"),
            }
        }
    }
}
