use std::collections::BTreeMap;
use super::jit::JitApi;
use super::process::Failed;
use super::record::{Isolation, Record, RootlessState};
use super::request::{Request, is_false};
use crate::githubapi::Client;
use crate::runnerpkg::{self, Asset};
use crate::toolchain::{self, Artifact, Tool};
use crate::{platform, task};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// An operating-system user that runs a runner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    /// Windows: the last part of the SID.
    pub uid: i64,
    pub gid: i64,
    pub groups: Vec<u32>,
    pub home: String,
    pub admin: bool,
    /// Windows only.
    pub sid: String,
}

/// What the computer reports about a runner service.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceState {
    pub installed: bool,
    pub running: bool,
    pub start_at_boot: bool,
    /// A job process is running under the runner user.
    pub busy: bool,
}

/// An account's access before the manager changed a path: its entries and
/// masks per file, and files that had no extended ACL.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AclSnapshot {
    pub recursive: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<AclRecord>,
}

/// One file's prior state. Empty fields mean none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AclRecord {
    pub path: String,
    /// The path's bytes, when they are not valid text.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub raw: Vec<u8>,
    /// The account's entry, such as r-x.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub access: String,
    /// Its default (inherited) entry.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default: String,
    /// The access mask, when the file had one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mask: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default_mask: String,
    /// It had a default ACL. Windows: its ACL was protected.
    #[serde(skip_serializing_if = "is_false")]
    pub has_default: bool,
}

/// The group whose members may use the Docker of this computer.
pub(super) const DOCKER_GROUP: &str = if cfg!(windows) { "docker-users" } else { "docker" };

/// How Docker is installed, for the review and the interface.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockerInfo {
    pub installed: bool,
    /// rootful, rootless, desktop or none.
    pub mode: String,
    /// What enabling Docker access changes.
    pub grant: String,
    /// Rootful access can be granted.
    pub supported: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// Rootless Docker can be set up for a runner user.
    pub rootless: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rootless_reason: String,
}

/// Changes to this computer. Each supported system implements it; tests use a
/// fake. Everything runs inside the privileged helper except service_state
/// and busy, which also work without privileges.
pub trait Host: Send + Sync {
    fn os(&self) -> &'static str;
    fn lookup_user(&self, name: &str) -> Result<Option<Account>>;
    fn create_user(&self, name: &str, home: &str) -> Result<Account>;
    fn delete_user(&self, account: &Account) -> Result<()>;
    /// Why an existing account cannot be a restricted runner user (login
    /// shell, password, sudo rules). Changes nothing.
    fn user_problems(&self, cancel: &CancellationToken, account: &Account) -> Vec<String>;
    /// Records the account's existing entries on path (and below it when
    /// recursive) before the first grant, and refuses a grant that would widen
    /// anyone else's effective access.
    fn snapshot_acl(&self, path: &str, account: &Account, recursive: bool) -> Result<AclSnapshot>;
    /// Adds access: read, write (recursive, inherited by new files) or
    /// traverse (this folder only), keeping any access in prior.
    fn grant(&self, path: &str, account: &Account, access: &str, prior: &AclSnapshot) -> Result<()>;
    /// Removes the account's entries on path and puts prior back; other
    /// accounts' entries stay untouched.
    fn restore_acl(&self, path: &str, account: &Account, prior: &AclSnapshot) -> Result<()>;
    /// Checks as the account; mode is read, write or traverse.
    fn can_access(&self, cancel: &CancellationToken, account: &Account, path: &str, mode: &str) -> bool;
    fn docker(&self) -> DockerInfo;
    /// Reports whether anything changed.
    fn docker_group(&self, account: &Account, add: bool) -> Result<bool>;
    /// Sets up rootless Docker and notes in done what it changed, also when it
    /// fails partway, so disable_rootless can undo exactly that.
    fn enable_rootless(&self, cancel: &CancellationToken, account: &Account, done: &mut RootlessState) -> Result<()>;
    fn disable_rootless(&self, cancel: &CancellationToken, account: &Account, undo: &RootlessState) -> Result<()>;
    /// Makes SSH and SFTP refuse exactly these users; none removes the policy.
    fn restrict_logins(&self, cancel: &CancellationToken, users: &[String]) -> Result<()>;
    /// Limits these user IDs to DNS, HTTP and HTTPS, or to the websites given, for which the system keeps the program
    /// running; none removes the limit.
    fn restrict_outbound(&self, cancel: &CancellationToken, users: &BTreeMap<i64, Option<Vec<String>>>, program: &[String]) -> Result<()>;
    /// Holds everything these user IDs run, their containers too, to most processors and memory; none removes the limits.
    fn limit_users(&self, _cancel: &CancellationToken, _limits: &BTreeMap<i64, (i64, i64)>) -> Result<()> {
        Ok(())
    }
    /// Whether limits end with the service's process, so they are set again after each start.
    fn limits_each_start(&self) -> bool {
        false
    }
    /// Sets the limits of a runner's running service.
    fn limit_service(&self, _record: &Record) -> Result<()> {
        Ok(())
    }
    /// Which isolation controls are in force for a runner.
    fn controls(&self, cancel: &CancellationToken, record: &Record, account: &Account) -> Vec<Isolation>;
    fn missing_dependencies(&self, request: Option<&Request>) -> Result<Vec<String>>;
    fn install_dependencies(&self, cancel: &CancellationToken, packages: &[String]) -> Result<()>;
    /// Downloads, verifies and unpacks asset into dir, private to root.
    fn stage(&self, cancel: &CancellationToken, dir: &str, asset: &Asset) -> Result<()>;
    fn run_as(&self, cancel: &CancellationToken, account: &Account, dir: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed>;
    fn install_service(&self, record: &Record, account: &Account) -> Result<()>;
    fn remove_service(&self, name: &str) -> Result<()>;
    fn control_service(&self, name: &str, action: &str) -> Result<()>;
    fn service_state(&self, name: &str) -> Result<ServiceState>;
    /// Whether this runner is running a job; an error means that is unknown.
    fn busy(&self, record: &Record, account: &Account) -> Result<bool>;
    fn logs(&self, record: &Record, lines: usize) -> Result<String>;
    /// Takes back the rights the manager recorded adding to the account (see
    /// note_added_right); runs when the last runner of a kept user goes.
    fn release_rights(&self, _account: &Account) -> Result<()> {
        Ok(())
    }

    /// Whether runners of one version share GitHub's files; only Linux does.
    fn shares_packages(&self) -> bool {
        cfg!(target_os = "linux")
    }

    /// Starts a program every hour as an administrator, or no longer.
    fn schedule_maintenance(&self, command: Option<&[String]>) -> Result<()>;

    /// How long fewer runners must be enough before a copy goes.
    fn idle_time(&self, minutes: u32) -> Duration {
        Duration::from_mins(minutes.into())
    }

    // What follows reaches the network; tests replace it.

    /// A verified official package; an empty version means the pinned one.
    fn release(&self, cancel: &CancellationToken, version: &str) -> Result<Asset> {
        task::wait(cancel, runnerpkg::release(version, platform::os(), platform::arch()))
    }

    fn resolve_tool(&self, cancel: &CancellationToken, tool: Tool, spec: &str) -> Result<Artifact> {
        task::wait(cancel, tool.resolve(spec, &super::toolchains::tool_platform()))
    }

    fn fetch_tool(&self, cancel: &CancellationToken, artifact: &Artifact, dir: &Path) -> Result<PathBuf> {
        task::wait(cancel, toolchain::download(artifact, dir))
    }

    fn jit_api(&self, token: &str, host: &str) -> Result<Box<dyn JitApi>> {
        Ok(Box::new(Client::new_for_host(token, host)?))
    }

    /// How often a waiting operation checks whether the job finished.
    fn idle_poll(&self) -> Duration {
        Duration::from_secs(2)
    }

    /// How often the supervisor checks whether a job finished.
    fn jit_poll(&self) -> Duration {
        Duration::from_secs(10)
    }
}
