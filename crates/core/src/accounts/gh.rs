use super::Profiles;
use crate::githubapi::{Client, User};
use crate::platform::{InWorkingDirectory, hide_console, look_path};
use crate::state::Account;
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliSession {
    pub host: String,
    pub login: String,
    pub state: String,
    pub active: bool,
}

pub(super) fn valid_selection(host: &str, login: &str) -> bool {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$").unwrap());
    static LOGIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,99}$").unwrap());
    host.len() <= 253 && host.contains('.') && host.parse::<IpAddr>().is_err() && LOGIN.is_match(login) && host.split('.').all(|l| LABEL.is_match(l))
}

fn executable() -> Result<PathBuf> {
    let missing = match look_path("gh") {
        Ok(path) => return Ok(path),
        Err(e) => e,
    };
    if missing.is::<InWorkingDirectory>() {
        bail!("GitHub CLI resolves to the working directory. Install gh in an application directory");
    }
    if cfg!(target_os = "macos")
        && let Some(path) = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"].iter().find_map(|p| look_path(p).ok())
    {
        return Ok(path);
    }
    bail!("GitHub CLI is unavailable. Install GitHub CLI or connect with a personal access token")
}

/// Runs GitHub CLI with its saved sessions only: tokens and hosts set in the
/// environment would answer for another account.
async fn run(limit: usize, args: &[&str]) -> Result<Zeroizing<Vec<u8>>> {
    const FAILED: &str = "GitHub CLI could not use the saved session. Check gh auth status or sign in again with gh auth login";
    const IGNORED: [&str; 10] = [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "GH_HOST",
        "GH_REPO",
        "GH_DEBUG",
        "DEBUG",
        "GH_PROMPT_DISABLED",
        "GH_NO_UPDATE_NOTIFIER",
    ];
    let mut command = std::process::Command::new(executable()?);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if IGNORED.iter().any(|ignored| name.eq_ignore_ascii_case(ignored)) {
            command.env_remove(name);
        }
    }
    command.env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    hide_console(&mut command);
    let mut child = tokio::process::Command::from(command).kill_on_drop(true).spawn().map_err(|_| anyhow!(FAILED))?;
    let mut output = Zeroizing::new(Vec::with_capacity(limit + 1)); // never moved while it grows
    let finished = async {
        if let Some(stdout) = child.stdout.take() {
            stdout.take(limit as u64 + 1).read_to_end(&mut output).await?;
        }
        child.wait().await
    };
    match tokio::time::timeout(Duration::from_secs(25), finished).await {
        Err(_) => bail!("GitHub CLI did not respond in time"),
        Ok(Ok(status)) if status.success() && output.len() <= limit => Ok(output),
        Ok(_) => bail!(FAILED),
    }
}

pub async fn cli_sessions() -> Result<Vec<CliSession>> {
    const QUERY: &str = ".hosts | to_entries | map(.value | map({host,login,state,active})) | add // []";
    let raw = run(256 << 10, &["auth", "status", "--no-refresh", "--json", "hosts", "--jq", QUERY]).await?;
    let mut sessions: Vec<CliSession> =
        crate::json::decode(&raw).map_err(|_| anyhow!("GitHub CLI returned an unreadable account list. Update GitHub CLI and retry"))?;
    sessions.retain(|s| s.host == "github.com" && valid_selection(&s.host, &s.login));
    Ok(sessions)
}

pub(super) async fn client(login: &str) -> Result<Client> {
    if !valid_selection("github.com", login) {
        bail!("select a github.com account from GitHub CLI");
    }
    let raw = run(2600, &["auth", "token", "--hostname", "github.com", "--user", login, "--no-refresh"]).await?;
    Client::new(std::str::from_utf8(&raw).unwrap_or_default().trim())
}

impl Profiles {
    /// Saves a github.com GitHub CLI session; the token stays with GitHub CLI.
    pub async fn add_cli(&self, login: &str) -> Result<Account> {
        let user: User = client(login).await?.get("/user").await?;
        if user.id <= 0 || !user.login.eq_ignore_ascii_case(login) {
            bail!("GitHub CLI returned a different account. Check gh auth status and retry");
        }
        if let Some(saved) = self.list()?.into_iter().find(|a| a.host == "github.com" && a.method == "gh" && a.github_id == user.id) {
            return Ok(saved);
        }
        let account = Account {
            id: Uuid::new_v4().to_string(),
            login: user.login,
            github_id: user.id,
            host: "github.com".into(),
            method: "gh".into(),
            ..Default::default()
        };
        self.db.add_account(&account)?;
        Ok(account)
    }
}
