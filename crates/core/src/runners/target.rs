use crate::githubapi;
use anyhow::{Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use url::Url;

/// A GitHub resource a runner registers with: a repository or an organization
/// on github.com. Records from versions that also managed enterprises and
/// GitHub Enterprise hosts keep their original host and scope, so supported
/// can refuse them instead of sending them to github.com.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    /// github.com; another host only in legacy records.
    pub host: String,
    /// repo or org; enterprise only in legacy records.
    pub scope: String,
    /// OWNER/REPO or ORG.
    pub name: String,
}

const NOT_A_TARGET: &str = "the URL must point to a repository or organization";

fn valid_segment(s: &str) -> bool {
    static SEGMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$").unwrap());
    SEGMENT.is_match(s)
}

/// Accepts the URL GitHub shows for a repository or organization, such as
/// https://github.com/OWNER/REPO or https://github.com/ORG.
pub fn parse_target(raw: &str) -> Result<Target> {
    let target = parse(raw)?;
    target.supported()?;
    Ok(target)
}

/// Also recognises the enterprise URLs and Enterprise hosts that older
/// versions saved, so their records stay readable.
pub(super) fn parse(raw: &str) -> Result<Target> {
    let raw = raw.trim();
    // Url resolves dot segments and drops an explicit default port, so those are read from the text.
    let (path, port) = raw
        .strip_prefix("https://")
        .map(|rest| rest.split_once('/').unwrap_or((rest, "")))
        .map(|(host, path)| (path, host.contains(':')))
        .unwrap_or_default();
    let url = match Url::parse(raw) {
        Ok(u) if raw.starts_with("https://") && !port && u.username().is_empty() && u.password().is_none() && u.query().is_none() && u.fragment().is_none() => u,
        _ => bail!("enter an https:// GitHub URL such as https://github.com/OWNER/REPO"),
    };
    let host = match url.host_str().unwrap_or("") {
        "www.github.com" => "github.com",
        host => host,
    };
    if host != "github.com" && !githubapi::legacy_host(host) {
        bail!("the URL has an invalid GitHub host name");
    }
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    if !parts.iter().all(|p| valid_segment(p)) {
        bail!(NOT_A_TARGET);
    }
    let (scope, name) = match parts[..] {
        ["enterprises", name] => ("enterprise", name.to_owned()),
        [owner, repo] => ("repo", format!("{owner}/{}", repo.strip_suffix(".git").unwrap_or(repo))),
        [org] => ("org", org.to_owned()),
        _ => bail!(NOT_A_TARGET),
    };
    Ok(Target { host: host.into(), scope: scope.into(), name })
}

impl Target {
    /// Explains why a target cannot be managed: an enterprise, or a GitHub
    /// Enterprise Server or GHE.com host saved by an older version. Such a
    /// runner keeps working; only changes that would contact GitHub are refused.
    pub fn supported(&self) -> Result<()> {
        if self.host != "github.com" {
            return Err(anyhow::anyhow!("{}: {}", self.url(), githubapi::removed_host(&self.host)));
        }
        if self.scope == "enterprise" {
            bail!("{} is an enterprise runner target; GitHub Runner Manager now manages repository and organization runners on github.com only (see docs/migration.md)", self.url());
        }
        Ok(())
    }

    /// The value the upstream runner expects for --url.
    pub fn url(&self) -> String {
        let folder = if self.scope == "enterprise" { "enterprises/" } else { "" };
        format!("https://{}/{folder}{}", self.host, self.name)
    }

    /// The page where GitHub shows a registration token.
    pub fn settings_url(&self) -> String {
        self.runners_url() + "/new"
    }

    /// The page that lists the runners, where Remove shows a removal token.
    pub fn runners_url(&self) -> String {
        if self.scope == "org" {
            return format!("https://{}/organizations/{}/settings/actions/runners", self.host, self.name);
        }
        format!("{}/settings/actions/runners", self.url())
    }

    /// Whether the target is exactly what parsing its URL would build. Legacy
    /// targets are valid records; supported decides if they are usable.
    pub fn valid(&self) -> Result<()> {
        if parse(&self.url())? != *self {
            bail!("invalid runner target");
        }
        Ok(())
    }
}
