use super::{AccessError, Client, StatusCode, runner_endpoint, valid_name, valid_token};
use anyhow::{Result, anyhow, bail};
use jiff::Timestamp;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Runner {
    pub id: i64,
    pub name: String,
    pub os: String,
    pub status: String,
    pub busy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ephemeral: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    pub labels: Vec<RunnerLabel>,
    #[serde(rename = "runner_group_id", skip_serializing_if = "is_zero")]
    pub group_id: i64,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(id: &i64) -> bool {
    *id == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerLabel {
    pub id: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerGroup {
    pub id: i64,
    pub name: String,
    pub visibility: String,
    pub default: bool,
    pub inherited: bool,
    pub allows_public_repositories: bool,
}

/// A short-lived secret supplied by GitHub. Use value only at the registration
/// boundary, through the runner's protected input.
#[derive(Clone, Serialize)]
pub struct RunnerToken {
    #[serde(skip)]
    secret: String,
    pub expires_at: Timestamp,
}

impl RunnerToken {
    pub fn value(&self) -> &str {
        &self.secret
    }
}

impl fmt::Display for RunnerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted runner token]")
    }
}

impl fmt::Debug for RunnerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Reads a runner ID in the one form GitHub writes it.
pub(super) fn runner_id(text: &str) -> Result<i64> {
    text.parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && id.to_string() == text)
        .ok_or_else(|| anyhow!("runner ID must be a positive decimal integer"))
}

impl Client {
    pub async fn inspect_runner(&self, scope: &str, target: &str, id: &str) -> Result<Runner> {
        let base = runner_endpoint(scope, target)?;
        let number = runner_id(id)?;
        let details: Value = self.get(&format!("{base}/{id}")).await?;
        let has_labels = details["labels"].is_array();
        let runner: Runner = serde_json::from_value(details).map_err(|_| anyhow!("invalid GitHub response"))?;
        if runner.id != number || runner.name.is_empty() || runner.status.is_empty() || !has_labels {
            bail!("GitHub returned invalid details for the requested runner");
        }
        Ok(runner)
    }

    pub async fn runner_groups(&self, scope: &str, target: &str) -> Result<Vec<RunnerGroup>> {
        if !valid_name(target) {
            bail!("invalid runner group target");
        }
        if scope != "org" {
            bail!("runner groups require an organization");
        }
        self.list_in(&format!("/orgs/{target}/actions/runner-groups"), "runner_groups")
            .await?
            .into_iter()
            .map(|mut item| {
                crate::json::drop_nulls(&mut item);
                serde_json::from_value(item).map_err(|_| anyhow!("invalid GitHub runner group"))
            })
            .collect()
    }

    pub async fn registration_token(&self, scope: &str, target: &str) -> Result<RunnerToken> {
        self.token_for(scope, target, "registration-token").await
    }

    pub async fn removal_token(&self, scope: &str, target: &str) -> Result<RunnerToken> {
        self.token_for(scope, target, "remove-token").await
    }

    async fn token_for(&self, scope: &str, target: &str, action: &str) -> Result<RunnerToken> {
        #[derive(Deserialize)]
        #[serde(default)]
        #[derive(Default)]
        struct Issued {
            token: String,
            expires_at: Timestamp,
        }
        let path = format!("{}/{action}", runner_endpoint(scope, target)?);
        let mut attempt = 1;
        let issued: Issued = loop {
            match self.send(Method::POST, &path, StatusCode::CREATED, None).await {
                // A new token is harmless to ask for again, and GitHub sometimes answers 5xx.
                Err(e) if attempt < 3 && e.downcast_ref::<AccessError>().is_some_and(|a| a.http >= 500) => {
                    tokio::time::sleep(self.retry_delay * attempt).await;
                    attempt += 1;
                }
                result => break result?,
            }
        };
        if !valid_token(&issued.token) || issued.expires_at <= Timestamp::now() {
            bail!("GitHub returned an invalid or expired runner token");
        }
        Ok(RunnerToken { secret: issued.token, expires_at: issued.expires_at })
    }
}
