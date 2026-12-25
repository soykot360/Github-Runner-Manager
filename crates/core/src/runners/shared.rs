//! Several runners may share one operating-system user. Who needs a shared
//! resource is read from the runner journals, so the answer survives crashes.
use super::host::{Account, AclSnapshot, Host};
use super::native::same_path;
use super::paths::{join, make_dir, unless_missing, within};
use super::record::{Record, ensure_state_dir, journal_dir, list_strict, write_journal};
use crate::json;
use anyhow::{Result, bail};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::io;

/// What a user had before, by path.
pub(super) type Priors = BTreeMap<String, AclSnapshot>;

/// The other managed runners that run as the same user. Fails when any
/// journal is unreadable, because that runner may be one of them.
pub(super) fn peers(record: &Record) -> Result<Vec<Record>> {
    let mut all = list_strict()?;
    all.retain(|r| r.request.user == record.request.user && r.request.name != record.request.name && !r.removed());
    Ok(all)
}

/// Whether another runner of the same user relies on the manager's access to
/// path, as a grant or as a traversed parent.
pub(super) fn needed_by_peers(others: &[Record], path: &str) -> bool {
    others.iter().flat_map(|r| &r.grants).any(|g| g.path == path || g.traverse.iter().any(|t| t == path))
}

/// Priors are kept per user, not per runner: the first grant on a path
/// records what the user had before, and the last runner to release it
/// restores that.
fn priors_dir() -> String {
    join(&journal_dir(), "acl")
}

pub(super) fn priors_path(user: &str) -> String {
    join(&priors_dir(), &format!("{user}.json"))
}

fn load<T: DeserializeOwned + Default>(path: &str, damaged: impl Fn() -> String) -> Result<T> {
    match fs_err::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        read => json::decode(&read?).or_else(|_| bail!(damaged())),
    }
}

pub(super) fn load_priors(user: &str) -> Result<Priors> {
    load(&priors_path(user), || format!("the saved folder permissions for {user} are damaged; nothing was changed"))
}

pub(super) fn save_priors(user: &str, priors: &Priors) -> Result<()> {
    if priors.is_empty() {
        return Ok(unless_missing(fs_err::remove_file(priors_path(user)))?);
    }
    ensure_state_dir()?;
    make_dir(&journal_dir(), 0o700)?;
    write_journal(&priors_dir(), -1, user, &serde_json::to_vec_pretty(priors)?)
}

/// Records the user's existing access to path before the first change, then
/// grants access while keeping that existing access.
pub(super) fn grant_path(host: &dyn Host, account: &Account, path: &str, access: &str) -> Result<()> {
    let mut priors = load_priors(&account.name)?;
    let prior = match priors.get(path) {
        Some(prior) => prior.clone(),
        None => {
            let prior = without_managed(host.snapshot_acl(path, account, access != "traverse")?, &priors);
            priors.insert(path.to_owned(), prior.clone());
            save_priors(&account.name, &priors)?; // saved before anything changes
            prior
        }
    };
    host.grant(path, account, access, &prior)
}

/// Replaces entries under paths the manager already changed with what those
/// paths had originally, so the manager's own access is never mistaken for
/// access the user had before.
fn without_managed(mut snapshot: AclSnapshot, priors: &Priors) -> AclSnapshot {
    let managed_by = |path: &str| priors.iter().find(|(p, s)| same_path(path, p) || (s.recursive && within(path, p)));
    snapshot.files = snapshot
        .files
        .into_iter()
        .flat_map(|file| match managed_by(&file.path) {
            Some((_, original)) => original.files.iter().filter(|o| o.path == file.path && o.raw == file.raw).cloned().collect(),
            None => vec![file],
        })
        .collect();
    snapshot
}

/// Restores the user's original access to path.
pub(super) fn release_path(host: &dyn Host, account: &Account, path: &str) -> Result<()> {
    let mut priors = load_priors(&account.name)?;
    let Some(prior) = priors.get(path) else {
        return Ok(()); // already restored
    };
    host.restore_acl(path, account, prior)?;
    priors.remove(path);
    save_priors(&account.name, &priors)
}

/// Rights the manager adds to a runner user (on Windows, the right to run as
/// a service) are recorded per user before the change, like priors, so the
/// last runner of that user takes back exactly those and a right the user
/// already had stays.
fn rights_dir() -> String {
    join(&journal_dir(), "rights")
}

pub(super) fn load_added_rights(user: &str) -> Result<Vec<String>> {
    load(&join(&rights_dir(), &format!("{user}.json")), || format!("the record of rights added to {user} is damaged; nothing was changed"))
}

pub(super) fn save_added_rights(user: &str, rights: &[String]) -> Result<()> {
    if rights.is_empty() {
        return Ok(unless_missing(fs_err::remove_file(join(&rights_dir(), &format!("{user}.json"))))?);
    }
    ensure_state_dir()?;
    make_dir(&journal_dir(), 0o700)?;
    write_journal(&rights_dir(), -1, user, &serde_json::to_vec(rights)?)
}

/// Records that the manager is about to give user right.
pub(super) fn note_added_right(user: &str, right: &str) -> Result<()> {
    let mut rights = load_added_rights(user)?;
    if rights.iter().any(|r| r == right) {
        return Ok(());
    }
    rights.push(right.to_owned());
    save_added_rights(user, &rights)
}
