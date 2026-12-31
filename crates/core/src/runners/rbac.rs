//! Roles extend what people may do through the helper beyond their own runners.
use super::host::Host;
use super::ipc::HelperRequest;
use super::native;
use super::paths::{join, make_dir};
use super::record::{ensure_state_dir, journal_dir, load_record, replace_file};
use super::request::{READ_WRITE, Request};
use crate::json;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::io;
use tokio_util::sync::CancellationToken;

const NAMES: &str = "role must be admin, operator, auditor or viewer";

/// The operations a role allows on every runner.
pub(super) fn role_operations(role: &str) -> Option<&'static [&'static str]> {
    Some(match role {
        // Every operation, and access management.
        "admin" => &[
            "install", "repair", "rename", "change-user", "edit-user", "register", "clean", "reconfigure", "jit", "toolchain", "toolchain-all", "remove", "control", "update", "rollback", "logs", "usage",
            "deps", "audit", "access", "backup", "restore", "schedule-clean", "schedule-backup", "autoscale",
        ],
        "operator" => &["repair", "clean", "schedule-clean", "reconfigure", "jit", "toolchain", "control", "update", "rollback", "logs", "usage", "deps"],
        "auditor" => &["logs", "usage", "audit"],
        "viewer" => &[], // listing only, which needs no helper; recorded for completeness
        _ => return None,
    })
}

/// Gives a role to an account or group of this computer, kept by name and ID
/// so a renamed or recreated account does not inherit it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessGrant {
    pub role: String,
    /// user or group.
    pub kind: String,
    pub name: String,
    /// uid or gid; a SID on Windows.
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessPolicy {
    pub grants: Vec<AccessGrant>,
}

/// Not .json, so it never meets a runner journal of the same name.
fn policy_file() -> String {
    join(&journal_dir(), "access.policy")
}

pub(super) fn load_policy() -> Result<AccessPolicy> {
    match fs_err::read(policy_file()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(AccessPolicy::default()),
        read => json::decode(&read?).map_err(|_| anyhow!("the access policy is damaged; an administrator must fix or delete {}", policy_file())),
    }
}

pub(super) fn save_policy(policy: &AccessPolicy) -> Result<()> {
    ensure_state_dir()?;
    make_dir(&journal_dir(), 0o700)?;
    native::secure_journal_dir(&journal_dir(), -1)?;
    replace_file(&policy_file(), &serde_json::to_vec_pretty(policy)?, 0o600)
}

/// The person a helper request acts for.
#[derive(Debug, Default)]
pub(super) struct Actor {
    /// An administrator of this computer.
    pub admin: bool,
    /// Granted by the access policy.
    pub roles: Vec<String>,
}

pub(super) fn actor_for(host: &dyn Host, owner: i64) -> Result<Actor> {
    let sid = native::owner_sid(owner);
    if owner == 0 && sid.is_empty() {
        return Ok(Actor { admin: true, roles: vec![] }); // root itself, without sudo
    }
    let person = native::person(&native::owner_id(owner, &sid)).context("the requesting account could not be identified")?;
    let admin = matches!(host.lookup_user(&person.name), Ok(Some(account)) if account.admin);
    let groups = native::group_ids(&person);
    let mut policy = load_policy()?;
    policy.grants.retain(|g| if g.kind == "group" { groups.contains(&g.id) } else { g.kind == "user" && g.id == person.id });
    Ok(Actor { admin, roles: policy.grants.into_iter().map(|g| g.role).collect() })
}

/// Operations that need administrator rights or a role granting them.
const ADMIN_ONLY: [&str; 6] = ["toolchain-all", "access", "audit", "backup", "restore", "schedule-backup"];

impl Actor {
    /// Whether a request is allowed, and whether it reaches runners other
    /// people set up.
    pub fn can(&self, operation: &str) -> (bool, bool) {
        let by_role = self.roles.iter().filter_map(|r| role_operations(r)).any(|ops| ops.contains(&operation));
        let admin_only = ADMIN_ONLY.contains(&operation);
        if by_role || (self.admin && admin_only) { (true, true) } else { (!admin_only, false) }
    }
}

impl Actor {
    /// Whether this person holds a role and is no administrator.
    fn delegated(&self) -> bool {
        let has = |role: &str| self.roles.iter().any(|r| r == role);
        !self.admin && !has("admin") && self.roles.iter().any(|r| role_operations(r).is_some_and(|ops| !ops.is_empty()))
    }
}

/// Choices that reach further than any runner: who jobs run as, which folders
/// they see, and Docker access that equals administrator rights. Checked when
/// no administrator approved the request.
fn needs_administrator(request: &HelperRequest) -> Result<()> {
    const ASK: &str = "your role does not allow this; ask an administrator of this computer to";
    match (request.op.as_str(), &request.request) {
        ("install", _) => bail!("{ASK} add the runner"),
        ("autoscale", _) => bail!("{ASK} add and remove runners by itself"),
        ("edit-user", _) => bail!("{ASK} change what its user may do"),
        ("change-user", _) => bail!("{ASK} move it to another user"),
        ("reconfigure", Some(want)) => {
            let have = load_record(&want.name)?.request;
            let rootful = |r: &Request| r.docker && r.docker_rootful;
            if want.user != have.user {
                bail!("{ASK} move it to another user");
            }
            if want.workspace != have.workspace {
                bail!("{ASK} give it another work folder");
            }
            if have.is_restricted() && !want.is_restricted() {
                bail!("{ASK} give it the Standard profile");
            }
            if (&want.target, want.jit, want.ephemeral, want.disable_update) != (&have.target, have.jit, have.ephemeral, have.disable_update) {
                bail!("{ASK} register it again");
            }
            if rootful(want) && !rootful(&have) {
                bail!("{ASK} give it the computer's Docker");
            }
            if want.folders.iter().any(|f| !have.folders.iter().any(|h| h.path == f.path && [&f.access, READ_WRITE].contains(&h.access.as_str()))) {
                bail!("{ASK} share more folders with it");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Applies the access policy to a request. Returns the owner the operation
/// should check; 0 means any runner.
pub(super) fn authorize(host: &dyn Host, request: &HelperRequest, owner: i64) -> Result<i64> {
    let actor = actor_for(host, owner)?;
    let (allowed, every_runner) = actor.can(&request.op);
    if !allowed {
        bail!("your role does not allow {}; an administrator can grant one with: ghrunner access grant", request.op);
    }
    if actor.delegated() && native::by_own_password() {
        needs_administrator(request)?;
    }
    Ok(if every_runner && request.op != "install" { 0 } else { owner })
}

/// The policy as shown to administrators.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessView {
    pub grants: Vec<AccessGrant>,
    /// The file that lets granted people who are not administrators authorize
    /// the helper.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sudoers: String,
}

/// Lists, grants or revokes a role. kind is user or group.
pub(super) fn change_access(cancel: &CancellationToken, action: &str, role: &str, kind: &str, name: &str) -> Result<AccessView> {
    let mut policy = load_policy()?;
    match action {
        "list" => {}
        "grant" | "revoke" => {
            role_operations(role).context(NAMES)?;
            let id = principal(kind, name)?;
            policy.grants.retain(|g| !(g.role == role && g.kind == kind && g.id == id));
            if action == "grant" {
                policy.grants.push(AccessGrant { role: role.into(), kind: kind.into(), name: name.into(), id });
            }
            save_policy(&policy)?;
            native::apply_sudoers(cancel, &policy.grants)?;
        }
        _ => bail!("access action must be list, grant or revoke"),
    }
    Ok(AccessView { grants: policy.grants, sudoers: native::SUDOERS.into() })
}

fn principal(kind: &str, name: &str) -> Result<String> {
    match kind {
        "user" => native::person_named(name).map(|p| p.id).with_context(|| format!("no user {name} on this computer")),
        "group" => native::group_named(name).with_context(|| format!("no group {name} on this computer")),
        _ => bail!("grant to a user or a group"),
    }
}

