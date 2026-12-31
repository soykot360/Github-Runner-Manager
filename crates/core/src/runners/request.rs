use super::host::DOCKER_GROUP;
use super::filter::site_problems;
use super::care::{env_problems, limit_problems, limits_text};
use super::native::{self, same_path};
use super::paths::{dir, is_clean, join, within};
use super::target::Target;
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// Access levels of a folder grant.
pub const READ_ONLY: &str = "read";
pub const READ_WRITE: &str = "write";

/// Profiles and outbound policies.
pub const RESTRICTED: &str = "restricted";
pub const STANDARD: &str = "standard";
pub const OUTBOUND_WEB: &str = "web";
/// Followed by the websites a runner may reach, with commas between them.
pub const OUTBOUND_SITES: &str = "sites:";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderGrant {
    pub path: String,
    pub access: String,
}

pub(super) fn is_zero(value: &i64) -> bool {
    *value == 0
}

pub(super) fn is_false(value: &bool) -> bool {
    !value
}

/// One runner setup. Desktop and CLI build the same value and call validate
/// and review on it before anything changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub target: Target,
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(skip_serializing_if = "is_false")]
    pub ephemeral: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub disable_update: bool,
    pub user: String,
    pub create_user: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workspace: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<FolderGrant>,
    #[serde(skip_serializing_if = "is_false")]
    pub docker: bool,
    /// Standard profile only.
    #[serde(skip_serializing_if = "is_false")]
    pub docker_rootful: bool,
    pub start_at_boot: bool,
    /// Empty or restricted (the default), or standard.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// Empty (any), web, or sites: and a list of websites.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub outbound: String,
    /// Registers just in time for each job; see supervise.
    #[serde(skip_serializing_if = "is_false")]
    pub jit: bool,
    /// A runner folder set up by hand whose registration this takes over.
    #[serde(rename = "adopt_from", skip_serializing_if = "String::is_empty")]
    pub adopt: String,
    /// Variables for jobs, such as a proxy; kept in plain text.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Linux: 150 is one and a half processors; 0 is no limit.
    #[serde(skip_serializing_if = "is_zero")]
    pub cpu_percent: i64,
    /// Linux: 0 is no limit.
    #[serde(skip_serializing_if = "is_zero")]
    pub memory_mb: i64,
    /// Take over the name from a runner GitHub already has. Asked per attempt,
    /// never saved.
    #[serde(skip_serializing_if = "is_false")]
    pub replace: bool,
}

/// Labels the runner adds itself, so they cannot be custom ones.
const BUILTIN_LABELS: [&str; 7] = ["self-hosted", "linux", "macos", "windows", "x64", "arm64", "arm"];

/// The label a new runner starts with: its own name, so a workflow can ask for exactly this runner. Built-in labels
/// are not given twice.
pub fn own_label(name: &str) -> &str {
    if BUILTIN_LABELS.contains(&name.to_lowercase().as_str()) { "" } else { name }
}

pub(super) fn valid_name(name: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$").unwrap());
    NAME.is_match(name)
}

/// The longest user name the system takes.
pub(super) const USER_LENGTH: usize = if cfg!(windows) { 20 } else { 31 };

/// The dedicated account name suggested for a runner.
pub fn default_user(name: &str) -> String {
    default_user_on(crate::platform::os(), name)
}

/// Windows leaves room for 16 characters of the name: the last ones, because names of runners differ at the end.
pub(super) fn default_user_on(os: &str, name: &str) -> String {
    let name = name.to_lowercase().replace(['.', '_'], "-");
    let (skip, take) = if os == "windows" { (name.chars().count().saturating_sub(16), 16) } else { (0, 27) };
    let name: String = name.chars().skip(skip).take(take).collect();
    format!("ghr-{}", if skip > 0 { name.trim_start_matches('-') } else { &name }).trim_end_matches('-').to_owned()
}

/// Everything the manager installs is in this folder. It has no spaces
/// because the upstream runner scripts do not quote every path.
pub fn base() -> String {
    #[cfg(test)]
    if let Some(base) = super::tests::BASE.with_borrow(Clone::clone) {
        return base;
    }
    native::default_base()
}

pub fn install_dir(name: &str) -> String {
    join(&join(&base(), "runners"), name)
}

pub fn default_workspace(name: &str) -> String {
    join(&join(&base(), "work"), name)
}

pub fn user_home(user: &str) -> String {
    join(&join(&base(), "home"), user)
}

/// The systemd unit, launchd label or Windows service of a managed runner.
pub fn service_name(name: &str) -> String {
    format!("io.github.soykot360.runner.{name}")
}

/// One line of the review before anything is applied, shared by Desktop and CLI.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewItem {
    pub title: String,
    pub detail: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub risk: String,
}

impl ReviewItem {
    pub fn new(title: &str, detail: impl Into<String>) -> ReviewItem {
        ReviewItem { title: title.into(), detail: detail.into(), risk: String::new() }
    }

    pub fn risk(self, risk: impl Into<String>) -> ReviewItem {
        ReviewItem { risk: risk.into(), ..self }
    }
}

pub(super) fn first_set<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.is_empty() { b } else { a }
}

impl Request {
    /// Whether both ask for the same runner. Replacing a name on GitHub is a
    /// choice for one attempt, not a setting, and start at boot can be turned
    /// on and off at any time.
    pub(super) fn same_settings(&self, other: &Request) -> bool {
        *self == Request { replace: self.replace, start_at_boot: self.start_at_boot, ..other.clone() }
    }

    /// The websites it may reach besides GitHub, if it has such a limit.
    pub(super) fn sites(&self) -> Option<Vec<&str>> {
        Some(self.outbound.strip_prefix(OUTBOUND_SITES)?.split(',').filter(|site| !site.is_empty()).collect())
    }

    pub(super) fn is_limited(&self) -> bool {
        self.cpu_percent != 0 || self.memory_mb != 0
    }

    /// Whether its user has a Docker of its own.
    pub(super) fn rootless(&self) -> bool {
        self.docker && !self.docker_rootful
    }

    /// Whether the restricted service-user profile applies: no login, SSH or
    /// sudo, a sandboxed service and only rootless Docker.
    pub fn is_restricted(&self) -> bool {
        self.profile != STANDARD
    }

    /// The chosen or the default workspace.
    pub fn workspace_for(&self) -> String {
        if self.workspace.is_empty() { default_workspace(&self.name) } else { self.workspace.clone() }
    }

    /// The rules both Desktop and CLI enforce. Facts about the computer (does
    /// the user exist, who owns a folder) are checked again by the helper.
    pub fn validate(&self) -> Result<()> {
        static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$").unwrap());
        static USER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z_][a-z0-9_-]{0,30}$").unwrap());
        static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^,\x00-\x1f\x7f]{1,100}$").unwrap());
        let mut problems = vec![];
        if let Err(e) = self.target.valid() {
            problems.push(e.to_string());
        }
        if !valid_name(&self.name) {
            problems.push("runner name: use 1-64 letters, digits, '.', '_' or '-', starting with a letter or digit".into());
        }
        if self.jit && (!self.adopt.is_empty() || self.ephemeral || self.start_at_boot) {
            problems.push("a JIT runner registers for each job: it cannot be adopted, ephemeral or started at boot".into());
        }
        if !self.adopt.is_empty() && (!is_clean(&self.adopt) || same_path(&self.adopt, &install_dir(&self.name))) {
            problems.push("adopt: give the hand-made runner folder as a clean absolute path outside the managed folders".into());
        }
        let mut seen = HashSet::new();
        for label in &self.labels {
            let key = label.to_lowercase();
            if !LABEL.is_match(label) {
                problems.push(format!("label {label:?}: use letters, digits, '.', '_' or '-'"));
            } else if BUILTIN_LABELS.contains(&key.as_str()) {
                problems.push(format!("label {label:?} is added by the runner automatically"));
            } else if seen.contains(&key) {
                problems.push(format!("label {label:?} is listed twice"));
            }
            seen.insert(key);
        }
        if self.labels.len() > 100 {
            problems.push("a runner can have at most 100 custom labels".into());
        }
        if !self.group.is_empty() && (self.target.scope == "repo" || !GROUP.is_match(&self.group)) {
            problems.push("runner groups apply to organization runners only".into());
        }
        if !USER.is_match(&self.user) || self.user.len() > USER_LENGTH || self.user == "root" {
            problems.push(format!("operating-system user: use 1-{USER_LENGTH} lowercase letters, digits, '_' or '-', not root"));
        }
        if !self.workspace.is_empty()
            && let Err(e) = check_path_syntax(&self.workspace)
        {
            problems.push(format!("workspace: {e}"));
        }
        let mut paths = HashSet::new();
        for folder in &self.folders {
            if let Err(e) = check_path_syntax(&folder.path) {
                problems.push(format!("folder {}: {e}", folder.path));
            }
            if folder.access != READ_ONLY && folder.access != READ_WRITE {
                problems.push(format!("folder {}: access must be read or write", folder.path));
            }
            if !paths.insert(&folder.path) {
                problems.push(format!("folder {} is listed twice", folder.path));
            }
        }
        if !["", RESTRICTED, STANDARD].contains(&self.profile.as_str()) {
            problems.push("profile must be restricted or standard".into());
        }
        if self.docker_rootful && (!self.docker || self.is_restricted()) {
            problems.push("rootful Docker is administrator-equivalent; it needs the standard profile and Docker access".into());
        }
        if !["", OUTBOUND_WEB].contains(&self.outbound.as_str()) && self.sites().is_none() {
            problems.push("outbound must be web, sites: with a list of websites, or empty for no restriction".into());
        }
        problems.extend(site_problems(self));
        problems.extend(env_problems(&self.env));
        problems.extend(limit_problems(self.cpu_percent, self.memory_mb));
        if self.folders.len() > 20 {
            problems.push("grant at most 20 additional folders".into());
        }
        if problems.is_empty() { Ok(()) } else { Err(anyhow!(problems.join("\n"))) }
    }

    /// Every change the setup would make on GitHub and this computer.
    pub fn review(&self, os: &str, credential: &str, dependencies: &[String]) -> Vec<ReviewItem> {
        let user = &self.user;
        let scope = match self.target.scope.as_str() {
            "repo" => "repository",
            "org" => "organization",
            _ => "",
        };
        let mut runner = match self.labels.len() {
            0 => format!("{}, default labels only", self.name),
            _ => format!("{}, default labels plus {}", self.name, self.labels.join(", ")),
        };
        if !self.group.is_empty() {
            runner += &format!(", group {}", self.group);
        }
        if self.ephemeral {
            runner += ", ephemeral (removed after one job)";
        }
        if self.disable_update {
            runner += ", automatic runner updates off";
        }
        if self.replace {
            runner += ", replacing a runner of that name on GitHub";
        }
        let mut account = match (os, self.create_user) {
            ("windows", true) => format!(
                "Create local account {user}: not an administrator, a random password nobody is told, console, Remote Desktop, network and batch sign-in denied; it gets the right to log on as a service"
            ),
            ("windows", false) => format!(
                "Use existing local account {user}, checked first: not an administrator, every sign-in already denied; it gets a new random password and the right to log on as a service"
            ),
            (_, true) => format!("Create {user}: not an administrator, own group, home {}, no login shell, locked password", user_home(user)),
            (_, false) => format!("Use existing account {user}, checked first: not an administrator, no login shell, no password, no sudo rules"),
        };
        account += if os == "windows" {
            ". Its password is replaced whenever the manager needs to act as it"
        } else if self.is_restricted() {
            ". Restricted: SSH and SFTP login denied, sudo cannot elevate"
        } else {
            ". Standard profile: no SSH denial or service sandbox"
        };
        let service = match os {
            "linux" => "systemd unit ",
            "darwin" => "launchd daemon ",
            "windows" => "Windows service ",
            _ => "",
        };
        let boot = if self.start_at_boot { "starts at boot" } else { "does not start at boot" };
        let folders = if self.folders.is_empty() {
            "None".to_owned()
        } else {
            let list: Vec<_> = self.folders.iter().map(|f| format!("{}{}", if f.access == READ_WRITE { "Read and write: " } else { "Read only: " }, f.path)).collect();
            format!("{}. Parent folders get traverse-only access where needed", list.join("; "))
        };
        let mut items = vec![
            ReviewItem::new("GitHub target", format!("{scope} {} on {}, using a {credential}", self.target.name, self.target.host)),
            ReviewItem::new("Runner", runner),
            ReviewItem::new("Service", format!("{service}{} running as {user}, {boot}; files in {}", service_name(&self.name), install_dir(&self.name))),
            ReviewItem::new(
                "Operating-system user",
                format!("{account}. Runners that share this user share its permissions and Docker access; use separate users for different policies"),
            ),
            ReviewItem::new("Workspace", format!("{} (only {user} can open it)", self.workspace_for())),
            ReviewItem::new("Extra folders", folders),
        ];
        if self.is_restricted() && os == "linux" {
            items.push(ReviewItem::new(
                "Service sandbox",
                "System folders read-only, private /tmp, other home folders hidden, no privilege gain (setuid and sudo blocked); writable: runner files, workspace, the user's home and read-and-write folders",
            ));
        }
        items.push(match (self.docker, self.docker_rootful) {
            (true, true) => ReviewItem::new("Docker", format!("Add {user} to the {DOCKER_GROUP} group"))
                .risk("Access to the Docker socket is equivalent to administrator access on this machine"),
            (true, false) => ReviewItem::new(
                "Docker",
                format!("Rootless Docker for {user}: its own daemon running as {user}, with a subordinate ID range and lingering user services. Containers run outside the service sandbox, as {user}"),
            ),
            _ => ReviewItem::new("Docker", "No access"),
        });
        let mut outbound = "Not restricted".to_owned();
        if self.outbound == OUTBOUND_WEB {
            outbound = format!(
                "Only DNS, HTTP and HTTPS leave this computer for {user}; SSH and every other port are blocked. Applies to all runners of this user. Hosts are not filtered: anything reachable on ports 80 and 443 stays reachable"
            );
            if os == "windows" {
                outbound += ". Enforced by Windows Firewall rules while a firewall profile is on";
            }
        }
        if let Some(sites) = self.sites() {
            let sites = if sites.is_empty() { String::new() } else { format!(" and {}", sites.join(", ")) };
            outbound = format!(
                "{user} reaches only this computer and, through a proxy the app runs here, GitHub{sites}. Programs that don't use proxy settings, SSH and name lookups are blocked. GitHub keeps job files on *.blob.core.windows.net, which others can use too"
            );
        }
        items.push(ReviewItem::new("Outbound network", outbound));
        if !self.env.is_empty() {
            let names: Vec<_> = self.env.keys().map(String::as_str).collect();
            items.push(ReviewItem::new("Variables", format!("Every job gets {}. They are kept in plain text on this computer", names.join(", "))));
        }
        if self.is_limited() {
            items.push(ReviewItem::new("Limits", limits_text(self, os)));
        }
        items.push(ReviewItem::new(
            "Dependencies",
            if dependencies.is_empty() { "Nothing to install".to_owned() } else { format!("Install from the system package manager: {}", dependencies.join(", ")) },
        ));
        items
    }
}

pub(super) fn check_path_syntax(path: &str) -> Result<()> {
    if !is_clean(path) || dir(path) == path || path.contains(native::FORBIDDEN) || !native::local_path(path) {
        bail!("use an absolute, normalized path");
    }
    for root in native::system_roots() {
        if within(path, &root) {
            bail!("system location {root} cannot be granted");
        }
    }
    if within(path, &base()) || within(&base(), path) {
        bail!("the runner manager's own files cannot be granted");
    }
    Ok(())
}
